//! Motorns renderare på PICA200.
//!
//! Den tredje implementationen av [`Backend`], efter wgpu och
//! mjukvarurasteriseraren. Att den gick att skriva utan att röra
//! `RenderList` är hela poängen med sömmen: listan säger *vad* som ska
//! ritas, och hårdvaran från 2011 får göra det på sitt sätt.
//!
//! # Vad som skiljer mot skrivbordet
//!
//! **Ljuset räknas per vertex.** PICA200 har ingen fragment-shader, bara
//! en kombinator med sex steg. Formeln bor därför i `ymer.v.pica` och
//! resultatet kommer ut som vertexfärg. Gouraud i stället för Phong; på
//! hårda kanter identiskt, på mjuka meshar syns brytningen.
//!
//! **Texturer måste vara tvåpotenser** mellan 8 och 1024, och lagras i
//! 8x8-brickor med Morton-ordning. `ymer-pica` sköter omläggningen och är
//! testad på skrivbordet.
//!
//! **Index är 16 bitar.** En mesh med fler än 65536 hörn avvisas när den
//! laddas, inte när den ritas.
//!
//! **Skärmen är roterad.** Framebufferten är 240x400, inte 400x240.
//! Kvartsvarvet läggs på i `ymer_pica::quarter_turns` och vilket av de
//! fyra som är rätt är en parameter, inte en gissning — se `Screen`.
//!
//! **Djupet går baklänges.** citro3d ställer in `C3D_DepthMap(-1, 0)`
//! och `GPU_GREATER`, alltså närplanet på 1 och fjärran på 0, medan
//! motorn projicerar som wgpu: 0 nära, 1 bort.
//! `ymer_pica::clip_correction` rättar det, och rättningen är testad på
//! x86 i stället för gissad här.

use std::collections::HashMap;

use citro3d::attrib;
use citro3d::buffer;
use citro3d::macros::include_shader;
use citro3d::math::{FVec4, Matrix4};
use citro3d::render::Target;
use citro3d::render::effect::CullMode;
use citro3d::texenv;
use citro3d::texture;
use citro3d::{Instance, shader};
use ctru::linear::LinearAllocator;

use ymer_core::{Mat4, MeshId, TextureId, Vec3};
use ymer_gfx::{Backend, DrawItem, MeshData, RenderList};

static SHADER: &[u8] = include_shader!("../assets/ymer.v.pica");

/// Vertexen som den ligger i GPU-minnet.
///
/// Samma fält som `ymer_gfx::Vertex` och samma ordning, men egen typ:
/// den här måste vara `repr(C)` *och* ligga i linjärt minne, och att
/// låtsas att de två är samma typ hade dolt att det är ett byte.
#[repr(C)]
#[derive(Clone, Copy)]
struct PicaVertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

struct Mesh {
    /// Äger sin vertexbuffert; `Info::add` tar den och räknar referenser.
    info: buffer::Info,
    indices: Vec<u16, LinearAllocator>,
    half_extents: Vec3,
}

struct Uniforms {
    mvp: citro3d::uniform::Index,
    model: citro3d::uniform::Index,
    /// Rad 0 = riktning mot ljuset, rad 1 = materialfärg.
    params: citro3d::uniform::Index,
}

/// Bygger en citro3d-matris ur rader.
///
/// `Matrix4::from_rows` tar `[FVec4; 4]`, inte `[[f32; 4]; 4]` — därav
/// omvägen. citro3d har också `From<glam::Mat4>` för uniformer, vilket
/// hade tagit bort hela den här funktionen, men den binder glam 0.30.5
/// medan motorn kör 0.33. Två olika `Mat4`-typer med samma namn, alltså,
/// och den genvägen hade kopplat ihop motorns glam-version med
/// citro3d:s. Det är inte värt en sparad rad.
fn matrix(rows: [[f32; 4]; 4]) -> Matrix4 {
    Matrix4::from_rows(rows.map(|row| FVec4::new(row[0], row[1], row[2], row[3])))
}

/// Allt utom GPU-instansen.
///
/// Skilt från `Instance` med flit. `render_frame_with` lånar instansen
/// under hela framen, så en `draw` som satt på samma struct hade inte
/// gått att anropa inifrån slingan. Med två fält lånas de var för sig.
/// Hur en lista ska behandla djupbufferten.
///
/// Samma tre lägen som wgpu-backenden och mjukvarurasteriseraren har.
/// De finns inte i citro3d:s säkra API, så de sätts med `C3D_DepthTest`
/// direkt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    /// Ogenomskinlig geometri: testa och skriv.
    TestWrite,
    /// Genomskinligt: testa, men skriv inte — annars skymmer det första
    /// genomskinliga objektet dem bakom sig.
    TestOnly,
    /// Gizmos och gränssnitt: syns alltid.
    Ignore,
}

impl Depth {
    /// Lägger om djuptestet.
    ///
    /// `GPU_GREATER` är citro3d:s eget val, satt i `C3D_Init` och
    /// återställt efter varje frame. Det står här igen i stället för att
    /// förlitas på, för raden blir läsbar och felet om citro3d byter
    /// synligt i en diff.
    fn apply(self) {
        let (enable, mask) = match self {
            Self::TestWrite => (true, ctru_sys::GPU_WRITE_ALL),
            Self::TestOnly => (true, ctru_sys::GPU_WRITE_COLOR),
            Self::Ignore => (false, ctru_sys::GPU_WRITE_COLOR),
        };
        // SÄKERHET: sätter bara global GPU-tillstånd, som
        // `Frame::set_cull_face` gör med `C3D_CullFace`.
        unsafe {
            citro3d_sys::C3D_DepthTest(enable, ctru_sys::GPU_GREATER, mask);
        }
    }
}

pub struct Resources {
    program: shader::Program,
    uniforms: Uniforms,
    attr_info: attrib::Info,
    meshes: Vec<Mesh>,
    textures: HashMap<u32, texture::Texture>,
    next_texture: u32,
    /// En vit 8x8 att binda när ett ritobjekt saknar textur.
    ///
    /// Inte en bekvämlighet: `Frame::draw_elements` *panikar* om
    /// kombinatorn läser en texturenhet som inte bundits den här framen.
    /// Ett otexturerat objekt — eller ett med ett id som inte finns —
    /// hade alltså tagit ner programmet, inte ritats fel.
    white: TextureId,
}

/// Renderaren.
pub struct Citro3dBackend {
    instance: Instance,
    resources: Resources,
    width: u32,
    height: u32,
}

impl Citro3dBackend {
    /// Startar GPU:n och laddar shadern.
    pub fn new(width: u32, height: u32) -> Result<Self, Box<dyn std::error::Error>> {
        let instance = Instance::new()?;

        let library = shader::Library::from_bytes(SHADER)?;
        let program = shader::Program::new(library.get(0)?)?;

        let uniforms = Uniforms {
            mvp: program.get_uniform("mvp")?,
            model: program.get_uniform("model")?,
            params: program.get_uniform("params")?,
        };

        // Layouten måste stämma med `.alias` i shadern: v0 position,
        // v1 normal, v2 uv. Går de isär ritas geometrin med normalerna
        // som koordinater, vilket ser ut som att meshen exploderat.
        let mut attr_info = attrib::Info::new();
        attr_info.add_loader(attrib::Register::V0, attrib::Format::Float, 3)?;
        attr_info.add_loader(attrib::Register::V1, attrib::Format::Float, 3)?;
        attr_info.add_loader(attrib::Register::V2, attrib::Format::Float, 2)?;

        let mut resources = Resources {
            program,
            uniforms,
            attr_info,
            meshes: Vec::new(),
            textures: HashMap::new(),
            next_texture: 0,
            // Fylls på nästa rad. Den vita texturen är det första som
            // laddas, så den får id 0 — samma id som `TEXTURE_NONE`.
            white: TextureId(0),
        };
        resources.white = resources.upload(&[255u8; 8 * 8 * 4], 8, 8, "vit");

        Ok(Self {
            instance,
            resources,
            width,
            height,
        })
    }

    pub fn instance_mut(&mut self) -> &mut Instance {
        &mut self.instance
    }

    /// Den vita reservtexturen, för ritobjekt utan egen.
    pub fn white(&self) -> TextureId {
        self.resources.white
    }

    /// Instansen och resurserna var för sig.
    ///
    /// Så här ritar man en frame:
    ///
    /// ```ignore
    /// let (instance, scene) = renderer.split();
    /// instance.render_frame_with(|mut frame| {
    ///     scene.draw(&mut frame, &list, Screen::Top);
    ///     frame
    /// });
    /// ```
    pub fn split(&mut self) -> (&mut Instance, &Resources) {
        (&mut self.instance, &self.resources)
    }
}

impl Resources {
    /// Ritar en lista.
    ///
    /// Skilt från [`Backend::render`], som inte får något mål: på en 3DS
    /// äger anroparen skärmarna, och samma lista ritas ofta till både
    /// övre och undre skärmen.
    pub fn draw(
        &self,
        frame: &mut citro3d::render::Frame,
        list: &RenderList,
        screen: Screen,
        turns: u8,
    ) {
        frame.bind_program(&self.program);
        frame.set_attr_info(&self.attr_info);

        // citro3d startar med `GPU_CULL_BACK_CCW`. Motorn ritar med
        // `cull_mode: None` och mjukvarurasteriseraren tar båda
        // vridningarna, så marken — en enda quad — hade försvunnit här
        // och bara här. Exakt samma fel som rasteriseraren hade.
        frame.set_cull_face(CullMode::None);

        // Kombinatorn ersätter fragment-shadern: textur gånger den färg
        // vertexshadern räknade fram. Otexturerade objekt binder den vita
        // texturen, så samma uppställning duger åt båda.
        let stage = texenv::TexEnv::new()
            .src(
                texenv::Mode::BOTH,
                texenv::Source::Texture0,
                Some(texenv::Source::PrimaryColor),
                None,
            )
            .func(texenv::Mode::BOTH, texenv::CombineFunc::Modulate);
        frame.set_texenvs(&[stage]);

        // Riktningen *mot* ljuset, normaliserad här så att shadern
        // slipper göra det en gång per vertex.
        let light = (-list.light_dir).normalize_or_zero();

        let camera = ymer_pica::camera(list.view_proj, turns);

        // Ordningen är listans, och djupläget byter en gång per lista
        // och inte en gång per objekt.
        Depth::TestWrite.apply();
        for item in &list.items {
            self.draw_item(frame, item, camera, light);
        }

        Depth::TestOnly.apply();
        for item in &list.sprite_items {
            self.draw_item(frame, item, camera, light);
        }

        Depth::Ignore.apply();
        for item in &list.overlay_items {
            self.draw_item(frame, item, camera, light);
        }

        // Gränssnittet i skärmrymd: transformen är redan pixlar, så bara
        // pixelmatrisen läggs på. Djupläget är kvar på `Ignore`.
        let (width, height) = screen.size();
        let ui = ymer_pica::ui_camera(width, height, turns);
        for item in &list.ui_items {
            self.draw_item(frame, item, ui, light);
        }
    }

    /// Laddar upp en textur och ger den ett id. Fel skrivs ut och ger
    /// den vita texturens id, så ett ritobjekt alltid har något att
    /// binda.
    fn upload(&mut self, rgba: &[u8], width: u32, height: u32, label: &str) -> TextureId {
        let tiled = match ymer_pica::tile_rgba8(rgba, width, height) {
            Ok(tiled) => tiled,
            Err(err) => {
                eprintln!("texturen \"{label}\" duger inte åt PICA200: {err}");
                return self.white;
            }
        };

        let params = texture::TextureParameters::new_2d(
            width as u16,
            height as u16,
            texture::ColorFormat::Rgba8,
        );
        let Ok(mut texture) = texture::Texture::new(params) else {
            eprintln!("kunde inte skapa texturen \"{label}\"");
            return self.white;
        };
        if let Err(err) = texture.load_image(&tiled, texture::Face::default()) {
            eprintln!("kunde inte ladda texturen \"{label}\": {err}");
            return self.white;
        }
        // Närmaste granne: samma som mjukvarurenderaren, så att de två
        // går att jämföra. Linjär filtrering finns och är nästa steg.
        texture.set_filter(texture::Filter::Nearest, texture::Filter::Nearest);
        texture.set_wrap(texture::Wrap::Repeat, texture::Wrap::Repeat);

        let id = self.next_texture;
        self.next_texture += 1;
        self.textures.insert(id, texture);
        TextureId(id)
    }

    fn draw_item(
        &self,
        frame: &mut citro3d::render::Frame,
        item: &DrawItem,
        camera: Mat4,
        light: Vec3,
    ) {
        let Some(mesh) = self.meshes.get(item.mesh.0 as usize) else {
            return;
        };

        let mvp = ymer_pica::rows(camera * item.transform);
        let model = ymer_pica::normal_rows(item.transform);

        frame.bind_vertex_uniform(self.uniforms.mvp, &matrix(mvp));
        frame.bind_vertex_uniform(
            self.uniforms.model,
            &matrix([model[0], model[1], model[2], [0.0, 0.0, 0.0, 1.0]]),
        );
        let [u_offset, v_offset, u_scale, v_scale] = item.uv_transform;
        frame.bind_vertex_uniform(
            self.uniforms.params,
            &matrix([
                [light.x, light.y, light.z, 0.0],
                [item.color.r, item.color.g, item.color.b, item.color.a],
                // Spritesheet-rutan. Shadern räknar `uv * zw + xy`, så
                // `[0, 0, 1, 1]` betyder hela texturen.
                [u_offset, v_offset, u_scale, v_scale],
                [0.0; 4],
            ]),
        );

        // Måste bindas varje objekt, och *något* måste bindas:
        // `draw_elements` panikar om kombinatorn läser en enhet som
        // inte fick en textur den här framen.
        let texture = self
            .textures
            .get(&item.texture.0)
            .or_else(|| self.textures.get(&self.white.0));
        if let Some(texture) = texture {
            frame.bind_texture(texture::Index::Texture0, texture);
        }

        frame.draw_elements(buffer::Primitive::Triangles, &mesh.info, &mesh.indices);
    }
}

/// Vilken skärm en lista ritas till.
///
/// Måtten skiljer, och framför allt: framebuffertarna är roterade ett
/// kvarts varv. Att räkna med 400x240 rakt av ger en bild på högkant.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Top,
    Bottom,
}

impl Screen {
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Top => (400, 240),
            Self::Bottom => (320, 240),
        }
    }

    /// Skärmens proportioner, för en kamera som byggs här i stället för
    /// av motorn. Oanvänd så länge `RenderList` kommer färdigprojicerad.
    #[allow(dead_code)]
    fn aspect(self) -> citro3d::math::AspectRatio {
        match self {
            Self::Top => citro3d::math::AspectRatio::TopScreen,
            Self::Bottom => citro3d::math::AspectRatio::BottomScreen,
        }
    }
}

impl Backend for Citro3dBackend {
    fn add_mesh(&mut self, data: &MeshData, label: &str) -> MeshId {
        let resources = &mut self.resources;
        let indices = match ymer_pica::narrow_indices(&data.indices) {
            Ok(indices) => indices,
            Err(worst) => {
                // Hellre en tom mesh med ett tydligt meddelande än
                // geometri som tyst faller bort.
                eprintln!(
                    "mesh \"{label}\" har index {worst}, men PICA200 klarar bara {}",
                    ymer_pica::MAX_VERTICES - 1
                );
                Vec::new()
            }
        };

        // `Buffer::new` kopierar själv in i linjärt minne, och `Info::add`
        // tar bufferten och äger den. Alltså behövs ingen egen
        // linjärallokering här — bara indexen måste ligga linjärt, för
        // `draw_elements` kräver just `Vec<I, LinearAllocator>`.
        let vertices: Vec<PicaVertex> = data
            .vertices
            .iter()
            .map(|vertex| PicaVertex {
                position: vertex.position,
                normal: vertex.normal,
                uv: vertex.uv,
            })
            .collect();

        let mut linear_indices = Vec::with_capacity_in(indices.len(), LinearAllocator);
        linear_indices.extend_from_slice(&indices);

        let mut info = buffer::Info::new();
        let _ = info.add(
            buffer::Buffer::new(&vertices),
            resources.attr_info.permutation(),
        );

        resources.meshes.push(Mesh {
            info,
            indices: linear_indices,
            half_extents: data.half_extents(),
        });
        MeshId(resources.meshes.len() as u32 - 1)
    }

    fn add_texture(&mut self, rgba: &[u8], width: u32, height: u32, label: &str) -> TextureId {
        self.resources.upload(rgba, width, height, label)
    }

    fn update_texture(&mut self, id: TextureId, rgba: &[u8], width: u32, height: u32) -> bool {
        let Ok(tiled) = ymer_pica::tile_rgba8(rgba, width, height) else {
            return false;
        };
        let Some(texture) = self.resources.textures.get_mut(&id.0) else {
            return false;
        };
        texture.load_image(&tiled, texture::Face::default()).is_ok()
    }

    fn half_extents(&self, mesh: MeshId) -> Option<Vec3> {
        self.resources
            .meshes
            .get(mesh.0 as usize)
            .map(|mesh| mesh.half_extents)
    }

    fn render(&mut self, _list: &RenderList) -> anyhow::Result<()> {
        // Går inte att uppfylla här: en frame på 3DS börjar och slutar
        // hos den som äger skärmarna, och en lista ritas ofta till två
        // skärmar. Använd `draw` inifrån `render_frame_with` i stället.
        anyhow::bail!("använd Citro3dBackend::draw inuti render_frame_with")
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}
