//! Presentationen ur `game.ron` (E-4): fönster, texturfilter, bakgrundsfärg och UI-typsnitt.
//! Rena funktioner, så att det runnern gör med manifestet går att testa utan fönster.

use crate::AppConfig;
use crate::manifest::{GameManifest, TextureFilter};

pub use ymer_game::font::{DEFAULT_FONT, ui_font_bytes};

impl AppConfig {
    /// Fönstret och renderarens inställningar för ett spel enligt dess manifest.
    pub fn for_game(manifest: &GameManifest) -> Self {
        Self {
            title: manifest.window_title().to_string(),
            width: manifest.window.width,
            height: manifest.window.height,
            resizable: manifest.window.resizable,
            texture_filter: match manifest.texture_filter {
                TextureFilter::Linear => ymer_render::TextureFilter::Linear,
                TextureFilter::Nearest => ymer_render::TextureFilter::Nearest,
            },
            clear_color: Some(manifest.clear_color),
        }
    }
}
