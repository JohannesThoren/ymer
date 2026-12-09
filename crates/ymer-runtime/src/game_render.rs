//! E-5: en bild av hela bildrutan utan fönster och GPU.
//!
//! Världens `RenderList` (samma `build_render_list` som fönstret använder) ritas med
//! `ymer-render-soft`, och modulens UI-träd läggs ut med `ymer-ui` och översätts med samma
//! `UiBackend` som fönstret till skärmitems, som mjukvarurenderaren ritar sist. Så blir
//! bilden samma bildruta som fönstret visar, bortsett från GPU:ns egna avrundningar.

use bevy_ecs::system::RunSystemOnce;
use ymer_core::{AssetSource, BUILTIN_CUBE, BUILTIN_PLANE, BUILTIN_QUAD, propagate_transforms};
use ymer_render::Assets;
use ymer_render::ymer_gfx::{Backend, primitives};
use ymer_render_soft::{SoftRenderer, TextureFilter};
use ymer_ui::{FontAtlas, Rect, State, TextMeasure};

use crate::game_runtime::GameRuntime;
use crate::manifest;
use crate::presentation::ui_font_bytes;
use crate::ui_backend::UiBackend;

impl GameRuntime {
    /// Ritar bildrutan som den ser ut nu: världen genom den första kameran och modulens UI
    /// ovanpå, i `width` x `height` pixlar (UI-skala 1). Följer `game.ron`s `clear_color`,
    /// `texture_filter` och `ui_font`. Spelet ändras inte: inga system körs och inga
    /// UI-händelser skapas; bara `GlobalTransform` räknas om ur `Transform`, som fönstret
    /// också gör före varje bild.
    ///
    /// Texturer (PNG) läses ur spelets tillgångskälla vid varje anrop. `.glb`-modeller ritas
    /// inte (importen kräver wgpu); en `MeshInstance` med ett okänt namn blir en kub.
    pub fn render_image(&mut self, width: u32, height: u32) -> image::RgbaImage {
        if width == 0 || height == 0 {
            return image::RgbaImage::new(width, height);
        }
        let mut soft = SoftRenderer::new(width, height);
        soft.set_texture_filter(match self.manifest().texture_filter {
            manifest::TextureFilter::Linear => TextureFilter::Linear,
            manifest::TextureFilter::Nearest => TextureFilter::Nearest,
        });
        let assets = soft_assets(&mut soft, self.source().as_ref());

        if let Err(err) = self.world_mut().run_system_once(propagate_transforms) {
            log::error!("render_image: could not update transforms: {err}");
        }
        let aspect = width as f32 / height as f32;
        let mut list = crate::build_render_list(self.world_mut(), aspect, &assets);
        list.clear_color = self.manifest().clear_color;

        if let Some(document) = self.ui_document() {
            let font = ui_font_bytes(self.manifest(), self.source().as_ref());
            match FontAtlas::from_font_bytes(font, 1024, 1024) {
                Ok(atlas) => {
                    let mut ui = UiBackend::new(atlas, &mut soft, &assets);
                    let viewport = Rect::new(0.0, 0.0, width as f32, height as f32);
                    let draw = {
                        let metrics: &dyn TextMeasure = ui.atlas();
                        let laid_out = ymer_ui::layout(&document, viewport, metrics);
                        ymer_ui::draw_with(&document, &laid_out, &State::default(), metrics)
                    };
                    // `build` rastrerar glyferna, `upload` lägger dem i atlasens textur.
                    let items = ui.build(&draw, &assets, 1.0);
                    ui.upload(&mut soft);
                    list.ui_items.extend(items);
                }
                Err(err) => log::error!("render_image: UI font: {err}"),
            }
        }

        if let Err(err) = soft.render(&list) {
            log::error!("render_image: {err:#}");
        }
        image::RgbaImage::from_raw(width, height, soft.rgba8())
            .expect("the software renderer gives width * height * 4 bytes")
    }
}

/// De inbyggda meshar (`Assets::new` gör samma sak mot wgpu) och spelets PNG-texturer,
/// uppladdade i mjukvarurenderaren.
fn soft_assets(soft: &mut SoftRenderer, source: &dyn AssetSource) -> Assets {
    let mut assets = Assets::default();
    assets.register_mesh(BUILTIN_CUBE, soft.add_mesh(&primitives::cube(1.0), "cube"));
    assets.register_mesh(
        BUILTIN_PLANE,
        soft.add_mesh(&primitives::plane(40.0), "plane"),
    );
    assets.register_mesh(BUILTIN_QUAD, soft.add_mesh(&primitives::quad(1.0), "quad"));
    for name in source.list("", "png") {
        let decoded = source
            .read(&name)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(image::load_from_memory(&bytes)?.to_rgba8()));
        match decoded {
            Ok(img) => {
                let id = soft.add_texture(img.as_raw(), img.width(), img.height(), &name);
                assets.register_texture(name, id);
            }
            Err(err) => log::warn!("render_image: could not load {name}: {err}"),
        }
    }
    assets
}
