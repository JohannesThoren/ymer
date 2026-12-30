//! En 2D-lista som PICA200 ritar med få anrop: [`Sprites`] är en [`Backend`] på processorsidan.
//!
//! - Små bilder packas i ett gemensamt texturark (en *sida*), stora får en egen. Sidorna är
//!   alltid tvåpotenser mellan 8 och 1024.
//! - [`Sprites::batch`] räknar om listans rutor till hörn i **skärmpixlar** och lägger rutor i följd
//!   med samma sida i en följd ([`Run`]): ett ritanrop var. Ordningen i listan behålls.
//! - [`Sprites::upload`] lämnar de sidor som ändrats, brickade som GPU:n vill ha dem.
//!
//! Bara platta rutor (motorns inbyggda `quad`) ritas; andra meshar räknas i [`Batch::dropped`].
//! Inget här länkar mot libctru: `3ds/` lägger hörnen i linjärminnet och anropar GPU:n, och
//! [`crate::soft`] ritar samma bunt på skrivbordet.

use ymer_core::{Color, Mat4, MeshId, TextureId, Vec3, Vec4};
use ymer_gfx::{Backend, DrawItem, MeshData, RenderList};

use crate::{MAX_TEXTURE, MIN_TEXTURE, check_size, tile_rgba8};

/// Ett ritanrop räknar hörn med 16 bitar.
pub const MAX_VERTICES: usize = 65_532;

/// Sidan på arket för små bilder, i texlar (1 MiB i RGBA8).
const SHEET: u32 = 512;
/// Bilder större än så här (någon sida) får en egen sida.
const SMALL: u32 = 128;

/// Ett hörn som det ligger i GPU-minnet.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpriteVertex {
    /// Skärmpixlar, origo uppe till vänster.
    pub position: [f32; 2],
    /// 0..1 över sidan, v nedåt (sidan laddas upp vänd, se [`Sprites::upload`]).
    pub uv: [f32; 2],
    /// sRGB, 8 bitar per kanal: kombinatorn multiplicerar med texturens sRGB-bytes.
    pub color: [u8; 4],
}

/// Hörnen `first..first + count` ritas som trianglar med sidan `page`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub page: usize,
    pub first: usize,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub vertices: Vec<SpriteVertex>,
    pub runs: Vec<Run>,
    /// Ritobjekt som inte kom med: inte en platt ruta, bakom kameran, eller över
    /// [`MAX_VERTICES`]. Rutor helt utanför bilden räknas inte.
    pub dropped: usize,
}

impl Batch {
    /// Lägger `other` efter den här bunten (ritordningen bevaras; följder med samma sida slås ihop).
    pub fn append(&mut self, other: &Batch) {
        let base = self.vertices.len();
        self.vertices.extend_from_slice(&other.vertices);
        for run in &other.runs {
            match self.runs.last_mut() {
                Some(last)
                    if last.page == run.page && last.first + last.count == base + run.first =>
                {
                    last.count += run.count;
                }
                _ => self.runs.push(Run {
                    page: run.page,
                    first: base + run.first,
                    count: run.count,
                }),
            }
        }
        self.dropped += other.dropped;
    }
}

struct Page {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    dirty: bool,
    /// Hyllpackningen: nästa lediga plats och radens höjd. `None` för en egen sida.
    shelf: Option<[u32; 3]>,
}

impl Page {
    fn new(width: u32, height: u32, shared: bool) -> Self {
        Page {
            width,
            height,
            rgba: vec![0; (width * height * 4) as usize],
            dirty: true,
            shelf: shared.then_some([0; 3]),
        }
    }

    /// En ledig plats, med en tom texel till nästa bild.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let [mut x, mut y, mut row] = self.shelf?;
        if x + w > self.width {
            (x, y, row) = (0, y + row + 1, 0);
        }
        if x + w > self.width || y + h > self.height {
            return None;
        }
        self.shelf = Some([x + w + 1, y, row.max(h)]);
        Some((x, y))
    }

    fn write(&mut self, slot: &Slot, rgba: &[u8]) {
        let row = (slot.w * 4) as usize;
        for (i, line) in rgba.chunks_exact(row).enumerate() {
            let at = (((slot.y + i as u32) * self.width + slot.x) * 4) as usize;
            self.rgba[at..at + row].copy_from_slice(line);
        }
        self.dirty = true;
    }
}

/// Var en textur ligger.
#[derive(Clone, Copy, Debug)]
struct Slot {
    page: usize,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// Ruttens hörn och storlek som andelar av sidan (u0, v0, bredd, höjd): uv:n räknas med en
    /// multiplikation i stället för en division per hörn. En division kostar ca 20 takter på ARM11.
    uv: [f32; 4],
}

/// Texturerna och meshlistan; se modulen.
#[derive(Default)]
pub struct Sprites {
    pages: Vec<Page>,
    /// Per `TextureId`; `None` är en bild som inte gick att ladda (ritas som textur 0).
    slots: Vec<Option<Slot>>,
    /// Halva storleken per `MeshId`, och om det är den platta 1x1-rutan.
    meshes: Vec<(Vec3, bool)>,
}

impl Sprites {
    /// Lämnar varje sida som ändrats sedan sist: `(sida, bredd, höjd, texlar)`. Texlarna är
    /// brickade ABGR. Raderna ligger nerifrån och upp, för PICA:s v = 0 är sidans sista rad;
    /// så blir v i [`SpriteVertex`] nedåt som i resten av motorn.
    pub fn upload(&mut self, mut to: impl FnMut(usize, u32, u32, &[u8])) {
        for (i, page) in self.pages.iter_mut().enumerate() {
            if !std::mem::take(&mut page.dirty) {
                continue;
            }
            let row = (page.width * 4) as usize;
            let flipped: Vec<u8> = page
                .rgba
                .chunks_exact(row)
                .rev()
                .flatten()
                .copied()
                .collect();
            match tile_rgba8(&flipped, page.width, page.height) {
                Ok(tiled) => to(i, page.width, page.height, &tiled),
                Err(err) => log::error!("textursida {i}: {err}"),
            }
        }
    }

    /// Texturminnet som sidorna tar på GPU:n.
    pub fn texture_bytes(&self) -> usize {
        self.pages.iter().map(|p| p.rgba.len()).sum()
    }

    /// Listan som hörn och ritanrop för en skärm på `width` x `height` pixlar. Världen klipps mot
    /// `list.scissor`, gränssnittet mot skärmen.
    pub fn batch(&self, list: &RenderList, width: u32, height: u32) -> Batch {
        let mut out = self.batch_world(list, width, height);
        self.push_ui(&mut out, &list.ui_items, width, height);
        out
    }

    /// Bara världens delar av [`Sprites::batch`] (utan `ui_items`): det som ändras varje bild.
    pub fn batch_world(&self, list: &RenderList, width: u32, height: u32) -> Batch {
        let mut out = Batch::default();
        let count = list.items.len() + list.sprite_items.len() + list.overlay_items.len();
        out.vertices.reserve(count * 6);
        let full = [0.0, 0.0, width as f32, height as f32];
        let area = list.scissor.map_or(full, |[x, y, w, h]| {
            [x as f32, y as f32, (x + w) as f32, (y + h) as f32]
        });
        // Klipprymd till pixlar.
        let to_pixels = Mat4::from_cols_array_2d(&[
            [width as f32 / 2.0, 0.0, 0.0, 0.0],
            [0.0, height as f32 / -2.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [width as f32 / 2.0, height as f32 / 2.0, 0.0, 1.0],
        ]);
        let view = View::new(to_pixels * list.view_proj);
        let mut color = ColorCache::default();
        for item in list
            .items
            .iter()
            .chain(&list.sprite_items)
            .chain(&list.overlay_items)
        {
            self.push(&mut out, item, &view, area, &mut color);
        }
        out
    }

    /// Bara gränssnittet ur en lista: skärmrutor som inte beror på kameran. Ändras sällan, så en
    /// värd kan behålla bunten (och GPU-minnet den lades i) tills listan byts.
    pub fn batch_ui(&self, items: &[DrawItem], width: u32, height: u32) -> Batch {
        let mut out = Batch::default();
        self.push_ui(&mut out, items, width, height);
        out
    }

    fn push_ui(&self, out: &mut Batch, items: &[DrawItem], width: u32, height: u32) {
        out.vertices.reserve(items.len() * 6);
        let full = [0.0, 0.0, width as f32, height as f32];
        let view = View::Affine(Affine::IDENTITY);
        let mut color = ColorCache::default();
        for item in items {
            self.push(out, item, &view, full, &mut color);
        }
    }

    fn slot(&self, id: TextureId) -> Option<Slot> {
        let get = |i: usize| self.slots.get(i).copied().flatten();
        get(id.0 as usize).or_else(|| get(0))
    }

    fn push(
        &self,
        out: &mut Batch,
        item: &DrawItem,
        view: &View,
        clip: [f32; 4],
        colors: &mut ColorCache,
    ) {
        let quad = self.meshes.get(item.mesh.0 as usize).is_some_and(|m| m.1);
        let (true, Some(slot)) = (quad, self.slot(item.texture)) else {
            out.dropped += 1;
            return;
        };
        let m = &item.transform;
        // Det vanliga fallet (2D-kamera, ruta utan vridning): bara fyra tal, och det som ligger helt
        // innanför klippet behöver ingen skärning.
        if let View::Affine(a) = view
            && a.aligned
            && m.x_axis.y == 0.0
            && m.y_axis.x == 0.0
        {
            let cx = a.x[0] * m.w_axis.x + a.x[3] * m.w_axis.w;
            let cy = a.y[1] * m.w_axis.y + a.y[3] * m.w_axis.w;
            let hx = a.x[0] * m.x_axis.x * 0.5;
            let hy = a.y[1] * m.y_axis.y * 0.5;
            // Vänster, höger, överkant (v = 0) och nederkant.
            let (xl, xr, yt, yb) = (cx - hx, cx + hx, cy + hy, cy - hy);
            if (xl >= clip[2] && xr >= clip[2])
                || (xl <= clip[0] && xr <= clip[0])
                || (yt >= clip[3] && yb >= clip[3])
                || (yt <= clip[1] && yb <= clip[1])
            {
                return;
            }
            let within =
                |a: f32, b: f32, lo: f32, hi: f32| a >= lo && a <= hi && b >= lo && b <= hi;
            let (x, u) = if within(xl, xr, clip[0], clip[2]) {
                ([xl, xr], [0.0, 1.0])
            } else {
                cut(xl, xr, clip[0], clip[2])
            };
            let (y, v) = if within(yt, yb, clip[1], clip[3]) {
                ([yt, yb], [0.0, 1.0])
            } else {
                cut(yt, yb, clip[1], clip[3])
            };
            let p = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
            let uv = [[u[0], v[0]], [u[1], v[0]], [u[1], v[1]], [u[0], v[1]]];
            return self.emit(out, &slot, item, p, uv, colors);
        }
        // Hörnen med uv (0,0), (1,0), (1,1), (0,1): v = 0 är lokalt uppåt. Rutans mitt och halva
        // sidor i pixlar: hörnen är mitt ± x ± y.
        let mut p = match view {
            View::Affine(a) => {
                let (c, x, y) = (
                    a.apply(m.w_axis, 1.0),
                    a.apply(m.x_axis, 0.5),
                    a.apply(m.y_axis, 0.5),
                );
                [
                    [c[0] - x[0] + y[0], c[1] - x[1] + y[1]],
                    [c[0] + x[0] + y[0], c[1] + x[1] + y[1]],
                    [c[0] + x[0] - y[0], c[1] + x[1] - y[1]],
                    [c[0] - x[0] - y[0], c[1] - x[1] - y[1]],
                ]
            }
            View::General(world) => {
                let (center, x, y) = (
                    *world * m.w_axis,
                    *world * m.x_axis * 0.5,
                    *world * m.y_axis * 0.5,
                );
                let corners = [
                    center - x + y,
                    center + x + y,
                    center + x - y,
                    center - x - y,
                ];
                if corners.iter().any(|c| c.w <= 0.0) {
                    out.dropped += 1;
                    return;
                }
                corners.map(|c| [c.x / c.w, c.y / c.w])
            }
        };
        let mut uv = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        if p.iter().all(|c| c[0] >= clip[2])
            || p.iter().all(|c| c[0] <= clip[0])
            || p.iter().all(|c| c[1] >= clip[3])
            || p.iter().all(|c| c[1] <= clip[1])
        {
            return;
        }
        // En axelriktad ruta skärs exakt, med uv:n trimmad lika mycket. En vriden lämnas hel:
        // skärmens kant klipper den ändå, bara `scissor` missar den.
        const FLAT: f32 = 1.0e-3;
        let flat = |a: f32, b: f32| (a - b).abs() < FLAT;
        if flat(p[0][1], p[1][1]) && flat(p[0][0], p[3][0]) {
            let (x, u) = cut(p[0][0], p[1][0], clip[0], clip[2]);
            let (y, v) = cut(p[0][1], p[3][1], clip[1], clip[3]);
            p = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
            uv = [[u[0], v[0]], [u[1], v[0]], [u[1], v[1]], [u[0], v[1]]];
        }
        self.emit(out, &slot, item, p, uv, colors);
    }

    /// Skriver rutans sex hörn (två trianglar) och lägger dem i en följd.
    #[inline]
    fn emit(
        &self,
        out: &mut Batch,
        slot: &Slot,
        item: &DrawItem,
        p: [[f32; 2]; 4],
        uv: [[f32; 2]; 4],
        colors: &mut ColorCache,
    ) {
        if out.vertices.len() + 6 > MAX_VERTICES {
            out.dropped += 1;
            return;
        }
        let [ox, oy, sx, sy] = item.uv_transform;
        let [u0, v0, du, dv] = slot.uv;
        let color = colors.encode(item.color);
        let corner = |i: usize| SpriteVertex {
            position: p[i],
            uv: [
                u0 + (ox + uv[i][0] * sx) * du,
                v0 + (oy + uv[i][1] * sy) * dv,
            ],
            color,
        };
        let v = [corner(0), corner(1), corner(2), corner(3)];
        let first = out.vertices.len();
        out.vertices
            .extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
        match out.runs.last_mut() {
            Some(run) if run.page == slot.page => run.count += 6,
            _ => out.runs.push(Run {
                page: slot.page,
                first,
                count: 6,
            }),
        }
    }
}

/// Hur modellrymd blir skärmpixlar.
enum View {
    /// Utan perspektiv (2D): två rader, ingen division.
    Affine(Affine),
    /// Allt annat: full matris och perspektivdivision.
    General(Mat4),
}

impl View {
    fn new(world: Mat4) -> Self {
        match Affine::from(&world) {
            Some(affine) => View::Affine(affine),
            None => View::General(world),
        }
    }
}

/// x- och y-raden i en matris vars w-rad är (0, 0, 0, w) med w > 0, delade med w.
struct Affine {
    x: [f32; 4],
    y: [f32; 4],
    /// Ingen vridning: x beror bara på modellens x, y bara på modellens y. Det är en 2D-kamera.
    aligned: bool,
}

impl Affine {
    const IDENTITY: Affine = Affine {
        x: [1.0, 0.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0, 0.0],
        aligned: true,
    };

    fn from(m: &Mat4) -> Option<Affine> {
        let w = m.w_axis.w;
        if m.x_axis.w != 0.0 || m.y_axis.w != 0.0 || m.z_axis.w != 0.0 || w.is_nan() || w <= 0.0 {
            return None;
        }
        let k = 1.0 / w;
        let x = [
            m.x_axis.x * k,
            m.y_axis.x * k,
            m.z_axis.x * k,
            m.w_axis.x * k,
        ];
        let y = [
            m.x_axis.y * k,
            m.y_axis.y * k,
            m.z_axis.y * k,
            m.w_axis.y * k,
        ];
        Some(Affine {
            aligned: x[1] == 0.0 && x[2] == 0.0 && y[0] == 0.0 && y[2] == 0.0,
            x,
            y,
        })
    }

    /// (x, y) i pixlar för `v` (w-komponenten ger platsen, 0 ger en riktning), gånger `scale`.
    #[inline]
    fn apply(&self, v: Vec4, scale: f32) -> [f32; 2] {
        [
            (self.x[0] * v.x + self.x[1] * v.y + self.x[2] * v.z + self.x[3] * v.w) * scale,
            (self.y[0] * v.x + self.y[1] * v.y + self.y[2] * v.z + self.y[3] * v.w) * scale,
        ]
    }
}

/// Sträckan `from..to` (i endera riktningen) skuren till `lo..hi`, och vilka andelar av den som
/// blev kvar.
fn cut(from: f32, to: f32, lo: f32, hi: f32) -> ([f32; 2], [f32; 2]) {
    let length = to - from;
    if length == 0.0 {
        return ([from, to], [0.0, 1.0]);
    }
    let ends = [from.clamp(lo, hi), to.clamp(lo, hi)];
    (ends, ends.map(|e| (e - from) / length))
}

/// Linjär färg till sRGB-bytes. Rutor i följd har nästan alltid samma färg, och `powf` är dyr på
/// en ARM11.
#[derive(Default)]
struct ColorCache(Option<(Color, [u8; 4])>);

impl ColorCache {
    fn encode(&mut self, color: Color) -> [u8; 4] {
        if color == Color::WHITE {
            return [255; 4];
        }
        match self.0 {
            Some((last, bytes)) if last == color => bytes,
            _ => {
                let bytes = crate::color_word(color).to_be_bytes();
                self.0 = Some((color, bytes));
                bytes
            }
        }
    }
}

impl Backend for Sprites {
    fn add_mesh(&mut self, data: &MeshData, _label: &str) -> MeshId {
        let half = data.half_extents();
        self.meshes.push((
            half,
            data.vertices.len() == 4 && half == Vec3::new(0.5, 0.5, 0.0),
        ));
        MeshId(self.meshes.len() as u32 - 1)
    }

    fn add_texture(&mut self, rgba: &[u8], width: u32, height: u32, label: &str) -> TextureId {
        let id = TextureId(self.slots.len() as u32);
        let whole = rgba.len() == (width * height * 4) as usize;
        if !whole || width == 0 || height == 0 || width > MAX_TEXTURE || height > MAX_TEXTURE {
            log::error!(
                "texturen {label:?} ({width}x{height}) går inte att ladda: högst {MAX_TEXTURE} per sida"
            );
            self.slots.push(None);
            return id;
        }
        let small = width <= SMALL && height <= SMALL;
        let shared = |pages: &mut Vec<Page>| {
            pages
                .iter_mut()
                .enumerate()
                .find_map(|(i, p)| p.place(width, height).map(|at| (i, at)))
        };
        let (page, (x, y)) = match small.then(|| shared(&mut self.pages)).flatten() {
            Some(found) => found,
            None => {
                let pot = |v: u32| v.next_power_of_two().max(MIN_TEXTURE);
                let mut page = if small {
                    Page::new(SHEET, SHEET, true)
                } else {
                    Page::new(pot(width), pot(height), false)
                };
                debug_assert!(check_size(page.width, page.height).is_ok());
                let at = page.place(width, height).unwrap_or((0, 0));
                self.pages.push(page);
                (self.pages.len() - 1, at)
            }
        };
        let (pw, ph) = (
            self.pages[page].width as f32,
            self.pages[page].height as f32,
        );
        let slot = Slot {
            page,
            x,
            y,
            w: width,
            h: height,
            uv: [
                x as f32 / pw,
                y as f32 / ph,
                width as f32 / pw,
                height as f32 / ph,
            ],
        };
        self.pages[page].write(&slot, rgba);
        self.slots.push(Some(slot));
        id
    }

    fn update_texture(&mut self, id: TextureId, rgba: &[u8], width: u32, height: u32) -> bool {
        let Some(slot) = self.slots.get(id.0 as usize).copied().flatten() else {
            return false;
        };
        if (slot.w, slot.h) != (width, height) || rgba.len() != (width * height * 4) as usize {
            return false;
        }
        self.pages[slot.page].write(&slot, rgba);
        true
    }

    fn half_extents(&self, mesh: MeshId) -> Option<Vec3> {
        self.meshes.get(mesh.0 as usize).map(|m| m.0)
    }

    fn render(&mut self, _list: &RenderList) -> anyhow::Result<()> {
        // Skärmarna ägs av den som ritar bunten.
        anyhow::bail!("Sprites ritar inte själv: använd batch och upload")
    }

    fn size(&self) -> (u32, u32) {
        crate::screen::Screen::Top.size()
    }
}
