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
        let mut out = Batch::default();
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
        let world = to_pixels * list.view_proj;
        let mut color = ColorCache::default();
        for item in list
            .items
            .iter()
            .chain(&list.sprite_items)
            .chain(&list.overlay_items)
        {
            self.push(&mut out, item, Some(&world), area, &mut color);
        }
        for item in &list.ui_items {
            self.push(&mut out, item, None, full, &mut color);
        }
        out
    }

    fn slot(&self, id: TextureId) -> Option<Slot> {
        let get = |i: usize| self.slots.get(i).copied().flatten();
        get(id.0 as usize).or_else(|| get(0))
    }

    fn push(
        &self,
        out: &mut Batch,
        item: &DrawItem,
        camera: Option<&Mat4>,
        clip: [f32; 4],
        colors: &mut ColorCache,
    ) {
        let quad = self.meshes.get(item.mesh.0 as usize).is_some_and(|m| m.1);
        let (true, Some(slot)) = (quad, self.slot(item.texture)) else {
            out.dropped += 1;
            return;
        };
        // Rutans mitt och halva sidor i pixlar: hörnen är mitt ± x ± y.
        let project = |v: Vec4| camera.map_or(v, |m| *m * v);
        let m = &item.transform;
        let (center, x, y) = (
            project(m.w_axis),
            project(m.x_axis) * 0.5,
            project(m.y_axis) * 0.5,
        );
        // Hörnen med uv (0,0), (1,0), (1,1), (0,1): v = 0 är lokalt uppåt.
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
        let mut p = corners.map(|c| [c.x / c.w, c.y / c.w]);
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
        if out.vertices.len() + 6 > MAX_VERTICES {
            out.dropped += 1;
            return;
        }
        let page = &self.pages[slot.page];
        let [ox, oy, sx, sy] = item.uv_transform;
        let color = colors.encode(item.color);
        let corner = |i: usize| SpriteVertex {
            position: p[i],
            uv: [
                (slot.x as f32 + (ox + uv[i][0] * sx) * slot.w as f32) / page.width as f32,
                (slot.y as f32 + (oy + uv[i][1] * sy) * slot.h as f32) / page.height as f32,
            ],
            color,
        };
        let first = out.vertices.len();
        out.vertices.extend([0, 1, 2, 0, 2, 3].map(corner));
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
        let slot = Slot {
            page,
            x,
            y,
            w: width,
            h: height,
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
