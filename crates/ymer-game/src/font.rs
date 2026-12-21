//! Typsnittet för spelets UI.

use ymer_core::AssetSource;

use crate::manifest::GameManifest;

/// Motorns inbyggda typsnitt för gränssnitt (debugkonsolen, och modulens UI när spelet inte
/// anger `ui_font`).
pub const DEFAULT_FONT: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");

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
