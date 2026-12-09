//! Presentationen ur `game.ron` (E-4): fönster, texturfilter, bakgrundsfärg och UI-typsnitt.
//! Rena funktioner, så att det runnern gör med manifestet går att testa utan fönster.

use ymer_core::AssetSource;

use crate::AppConfig;
use crate::manifest::GameManifest;

/// Motorns inbyggda typsnitt för gränssnitt (debugkonsolen, och modulens UI när spelet inte
/// anger `ui_font`).
pub const DEFAULT_FONT: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");

impl AppConfig {
    /// Fönstret och renderarens inställningar för ett spel enligt dess manifest.
    pub fn for_game(manifest: &GameManifest) -> Self {
        Self {
            title: manifest.window_title().to_string(),
            width: manifest.window.width,
            height: manifest.window.height,
            resizable: manifest.window.resizable,
            texture_filter: manifest.texture_filter.into(),
            clear_color: Some(manifest.clear_color),
        }
    }
}

/// Typsnittet för modulens UI: filen `ui_font` ur spelpaketet (mods ovanpå), annars motorns.
/// En fil som saknas eller inte är ett typsnitt loggas som fel och ger motorns typsnitt, så att
/// spelet ändå startar och felet syns.
pub fn ui_font_bytes(manifest: &GameManifest, source: &dyn AssetSource) -> Vec<u8> {
    let Some(path) = &manifest.ui_font else {
        return DEFAULT_FONT.to_vec();
    };
    let bytes = match source.read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            log::error!("ui_font {path}: {err}; using the engine font");
            return DEFAULT_FONT.to_vec();
        }
    };
    match ymer_ui::Font::from_bytes(bytes.clone()) {
        Ok(_) => bytes,
        Err(err) => {
            log::error!("ui_font {path} is not a usable font: {err}; using the engine font");
            DEFAULT_FONT.to_vec()
        }
    }
}
