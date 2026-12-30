//! Ritar en [`Batch`] med PICA200: ett anrop per följd av rutor med samma textursida.
//!
//! Allt som går att räkna fel (ark, uv, klippning, färg, rotation) ligger i `ymer-pica` och
//! testas på skrivbordet. Här finns bara det som kräver GPU:n.

use anyhow::{Result, anyhow};
use citro3d::macros::include_shader;
use citro3d::math::{FVec4, Matrix4};
use citro3d::render::{ClearFlags, Frame, ScreenTarget, Target as _};
use citro3d::{Instance, attrib, buffer, shader, texenv, texture};
use ctru::services::gfx::Gfx;
use ymer_core::Color;
use ymer_pica::screen::Screen;
use ymer_pica::sprites::{Batch, Run, SpriteVertex, Sprites};

static SHADER: &[u8] = include_shader!("../assets/sprite.v.pica");

/// En skärms hörn i linjärminnet och dess ritanrop.
struct Geometry {
    info: buffer::Info,
    runs: Vec<Run>,
}

struct Resources {
    program: shader::Program,
    mvp: citro3d::uniform::Index,
    attributes: attrib::Info,
    /// Per sida i [`Sprites`].
    pages: Vec<Option<texture::Texture>>,
}

/// Gränssnittets hörn för en skärm, kvar i linjärminnet mellan bilderna så länge listan är densamma.
struct UiGeometry {
    stamp: u64,
    geometry: Geometry,
}

/// GPU:n, de två rendermålen och texturerna. Fälten släpps i ordning: målen före `instance`.
pub struct SpriteGpu<'gfx> {
    top: ScreenTarget<'gfx>,
    bottom: ScreenTarget<'gfx>,
    resources: Resources,
    /// Förra bildens hörn: GPU:n kan läsa dem ända tills nästa bild börjar.
    previous: Option<[Geometry; 2]>,
    /// Gränssnittet per skärm (övre, undre), byggt av `Handheld::ui_stamp`s lista.
    ui: [Option<UiGeometry>; 2],
    /// Utbytta gränssnittshörn som förra bilden kan läsa än: släpps när nästa bild börjat.
    retired: Vec<Geometry>,
    instance: Instance,
}

fn c3d(what: &str) -> impl Fn(citro3d::Error) -> anyhow::Error + '_ {
    // `citro3d::Error` har varken `Display` eller `std::error::Error`.
    move |err| anyhow!("{what}: {err:?}")
}

impl<'gfx> SpriteGpu<'gfx> {
    /// Tar över båda skärmarna; ingen `Console` får vara igång.
    pub fn new(gfx: &'gfx Gfx) -> Result<Self> {
        let instance = Instance::new().map_err(c3d("GPU:n startar inte"))?;
        // Rendermålen ligger i VRAM (720 kB av 6 MB). Inget djup: listan är redan i ordning.
        let top = instance
            .render_target(240, 400, gfx.top_screen.borrow_mut(), None)
            .map_err(c3d("ovre skarmens rendermal"))?;
        let bottom = instance
            .render_target(240, 320, gfx.bottom_screen.borrow_mut(), None)
            .map_err(c3d("undre skarmens rendermal"))?;

        let library = shader::Library::from_bytes(SHADER).map_err(|e| anyhow!("shadern: {e}"))?;
        let entry = library
            .get(0)
            .ok_or_else(|| anyhow!("shaderbiblioteket saknar program 0"))?;
        let program = shader::Program::new(entry).map_err(|e| anyhow!("shadern: {e}"))?;
        let mvp = program
            .get_vertex_uniform("mvp")
            .map_err(c3d("shaderns mvp"))?;

        // Samma ordning som `SpriteVertex` och `.alias` i shadern.
        let mut attributes = attrib::Info::new();
        for (register, format, count) in [
            (attrib::Register::V0, attrib::Format::Float, 2),
            (attrib::Register::V1, attrib::Format::Float, 2),
            (attrib::Register::V2, attrib::Format::UnsignedByte, 4),
        ] {
            attributes
                .add_loader(register, format, count)
                .map_err(c3d("hornformatet"))?;
        }
        Ok(SpriteGpu {
            top,
            bottom,
            resources: Resources {
                program,
                mvp,
                attributes,
                pages: Vec::new(),
            },
            previous: None,
            ui: [None, None],
            retired: Vec::new(),
            instance,
        })
    }

    /// Är skärmens (0 övre, 1 undre) gränssnitt redan byggt för `stamp`?
    pub fn ui_current(&self, screen: usize, stamp: u64) -> bool {
        self.ui[screen].as_ref().is_some_and(|ui| ui.stamp == stamp)
    }

    /// Lägger skärmens gränssnitt i linjärminnet; det ritas sedan i varje bild tills det byts.
    pub fn set_ui(&mut self, screen: usize, stamp: u64, batch: Batch) -> Result<()> {
        let geometry = geometry(self.resources.attributes.permutation(), batch)?;
        let old = self.ui[screen].replace(UiGeometry { stamp, geometry });
        self.retired.extend(old.map(|ui| ui.geometry));
        Ok(())
    }

    /// Laddar upp de textursidor som ändrats; ger hur många.
    pub fn upload(&mut self, sprites: &mut Sprites) -> Result<usize> {
        let pages = &mut self.resources.pages;
        let mut result = Ok(());
        let mut count = 0;
        sprites.upload(|page, width, height, tiled| {
            count += 1;
            if pages.len() <= page {
                pages.resize_with(page + 1, || None);
            }
            if let Err(err) = load(&mut pages[page], width, height, tiled) {
                result = Err(err.context(format!("textursida {page} ({width}x{height})")));
            }
        });
        result.map(|()| count)
    }

    /// Ritar båda skärmarna (världen, sedan gränssnittet från `set_ui`) och visar dem vid nästa
    /// bildväxling.
    pub fn draw(&mut self, [top, bottom]: [(Batch, Color); 2]) -> Result<()> {
        let permutation = self.resources.attributes.permutation();
        // Framebuffertarna är BGR8; fyllningen tar de låga 24 bitarna (se `main.rs`).
        let clear = [top.1, bottom.1].map(|color| ymer_pica::color_word(color) >> 8);
        let now = [geometry(permutation, top.0)?, geometry(permutation, bottom.0)?];

        let SpriteGpu {
            top,
            bottom,
            resources,
            instance,
            ui,
            ..
        } = self;
        instance.render_frame_with(|mut frame| {
            for (target, world, ui, screen, clear) in [
                (top, &now[0], &ui[0], Screen::Top, clear[0]),
                (bottom, &now[1], &ui[1], Screen::Bottom, clear[1]),
            ] {
                target.clear(ClearFlags::COLOR, clear, 0);
                if frame.select_render_target(&*target).is_ok() {
                    let ui = ui.as_ref().map(|ui| &ui.geometry);
                    resources.draw(&mut frame, [Some(world), ui], screen);
                }
            }
            frame
        });
        // Bilden innan är klar när den här började.
        self.previous = Some(now);
        self.retired.clear();
        Ok(())
    }
}

/// Hörnen i linjärminnet.
fn geometry(permutation: attrib::Permutation, batch: Batch) -> Result<Geometry> {
    let mut info = buffer::Info::new();
    if !batch.vertices.is_empty() {
        info.add(
            buffer::Buffer::new::<SpriteVertex>(&batch.vertices),
            permutation,
        )
        .map_err(c3d("hornen"))?;
    }
    Ok(Geometry {
        info,
        runs: batch.runs,
    })
}

fn load(slot: &mut Option<texture::Texture>, width: u32, height: u32, tiled: &[u8]) -> Result<()> {
    if slot.is_none() {
        let params = texture::TextureParameters::new_2d(
            width as u16,
            height as u16,
            texture::ColorFormat::Rgba8,
        );
        let mut texture = texture::Texture::new(params).map_err(c3d("inget minne for texturen"))?;
        texture.set_filter(texture::Filter::Nearest, texture::Filter::Nearest);
        texture.set_wrap(texture::Wrap::ClampToEdge, texture::Wrap::ClampToEdge);
        *slot = Some(texture);
    }
    if let Some(texture) = slot {
        texture
            .load_image(tiled, texture::Face::default())
            .map_err(c3d("uppladdningen"))?;
    }
    Ok(())
}

impl Resources {
    fn draw<'a>(
        &'a self,
        frame: &mut Frame<'a>,
        geometries: [Option<&'a Geometry>; 2],
        screen: Screen,
    ) {
        frame.bind_program(&self.program);
        frame.set_attr_info(&self.attributes);
        // Textur gånger hörnfärg.
        let stage = texenv::TexEnv::new()
            .src(
                texenv::Mode::BOTH,
                texenv::Source::Texture0,
                Some(texenv::Source::PrimaryColor),
                None,
            )
            .func(texenv::Mode::BOTH, texenv::CombineFunc::Modulate);
        frame.set_texenvs(&[stage]);
        // SAFETY: ställer bara in GPU-läget för de följande anropen i den här bilden. Utan
        // djupbuffert finns inget att testa mot, och världens och gränssnittets rutor är vända
        // åt olika håll.
        unsafe {
            citro3d_sys::C3D_DepthTest(false, ctru_sys::GPU_ALWAYS, ctru_sys::GPU_WRITE_COLOR);
            citro3d_sys::C3D_CullFace(ctru_sys::GPU_CULL_NONE);
        }
        let rows = ymer_pica::rows(screen.ortho());
        let mvp = Matrix4::from_rows(rows.map(|r| FVec4::new(r[0], r[1], r[2], r[3])));
        frame.bind_vertex_uniform(self.mvp, mvp);

        for geometry in geometries.into_iter().flatten() {
            for run in &geometry.runs {
                let Some(Some(texture)) = self.pages.get(run.page) else {
                    continue;
                };
                frame.bind_texture(texture::Index::Texture0, texture);
                // citro3d-rs räknar slutet inklusive det sista hörnet.
                let range = run.first as u16..(run.first + run.count - 1) as u16;
                if let Err(err) =
                    frame.draw_arrays(buffer::Primitive::Triangles, &geometry.info, Some(range))
                {
                    log::error!("ritanrop: {err:?}");
                }
            }
        }
    }
}
