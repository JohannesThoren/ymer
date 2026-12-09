//! Spelmanifestet `game.ron`: det `GameRuntime` läser för att ladda ett spel.
//! Editorns export genererar filen från `project.ymer`; runtimen känner inte
//! till projekt.
//!
//! Presentationsfälten (`window`, `texture_filter`, `clear_color`, `ui_font`) är valfria
//! och har standardvärden, så ett äldre manifest läses som förut och formatet förblir 1.
//! Standardvärden skrivs inte tillbaka. Okända fält är fel. `net` (E-11, E-12) listar de
//! nätscheman spelet får använda; utan det har modulen inget nät.

use serde::{Deserialize, Serialize};
use ymer_core::Color;

pub const MANIFEST_FILE: &str = "game.ron";
/// Den formatversion den här runtimen förstår.
pub const SUPPORTED_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameManifest {
    pub format: u32,
    pub name: String,
    /// Sökväg till spelmodulen (`.wasm`) i spelpaketet.
    pub module: String,
    pub start_scene: String,
    /// Fönstret runnern öppnar.
    #[serde(default, skip_serializing_if = "is_default")]
    pub window: WindowSettings,
    /// Hur texturer samplas när de skalas; `Nearest` för pixelart.
    #[serde(default, skip_serializing_if = "is_default")]
    pub texture_filter: TextureFilter,
    /// Bakgrundsfärgen (linjär RGBA) där ingenting ritas.
    #[serde(
        default = "default_clear_color",
        skip_serializing_if = "is_default_clear_color"
    )]
    pub clear_color: Color,
    /// Typsnitt (TTF/OTF, sökväg i spelpaketet) för modulens UI. `None` ger motorns
    /// inbyggda typsnitt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_font: Option<String>,
    /// E-11, E-12: scheman som modulen får använda för nätet (`ws`, `wss` för `net_connect`,
    /// `http`, `https` för `http_start`). Tomt (standard): inget nät, anropen misslyckas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net: Vec<String>,
}

/// Scheman som får stå i `net`.
pub const NET_SCHEMES: [&str; 4] = ["ws", "wss", "http", "https"];

/// `window: (title, width, height, resizable)` i `game.ron`. Varje fält är valfritt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowSettings {
    /// Fönstrets titel. Tom betyder spelets `name`.
    pub title: String,
    /// Fönstrets innermått i logiska punkter.
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: String::new(),
            width: 1280,
            height: 720,
            resizable: true,
        }
    }
}

/// Texturfilter för hela spelet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextureFilter {
    /// Mjuk interpolation. Standard.
    #[default]
    Linear,
    /// Närmaste granne: skarpa pixlar.
    Nearest,
}

impl From<TextureFilter> for ymer_render::TextureFilter {
    fn from(filter: TextureFilter) -> Self {
        match filter {
            TextureFilter::Linear => Self::Linear,
            TextureFilter::Nearest => Self::Nearest,
        }
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Samma bakgrund som renderarna har utan manifest.
fn default_clear_color() -> Color {
    ymer_render::RenderList::default().clear_color
}

fn is_default_clear_color(color: &Color) -> bool {
    *color == default_clear_color()
}

impl GameManifest {
    /// Ett manifest med standardvärden för allt utom de fyra obligatoriska fälten.
    pub fn new(
        name: impl Into<String>,
        module: impl Into<String>,
        start_scene: impl Into<String>,
    ) -> Self {
        Self {
            format: SUPPORTED_FORMAT,
            name: name.into(),
            module: module.into(),
            start_scene: start_scene.into(),
            window: WindowSettings::default(),
            texture_filter: TextureFilter::default(),
            clear_color: default_clear_color(),
            ui_font: None,
            net: Vec::new(),
        }
    }

    pub fn from_ron(text: &str) -> anyhow::Result<Self> {
        let manifest: Self =
            ron::from_str(text).map_err(|err| anyhow::anyhow!("{MANIFEST_FILE}: {err}"))?;
        anyhow::ensure!(
            manifest.format == SUPPORTED_FORMAT,
            "{MANIFEST_FILE}: format {} stöds inte (den här runtimen kan format {SUPPORTED_FORMAT})",
            manifest.format
        );
        anyhow::ensure!(
            !manifest.name.trim().is_empty(),
            "{MANIFEST_FILE}: name saknas"
        );
        anyhow::ensure!(
            !manifest.module.trim().is_empty(),
            "{MANIFEST_FILE}: module saknas"
        );
        anyhow::ensure!(
            manifest.window.width > 0 && manifest.window.height > 0,
            "{MANIFEST_FILE}: window.width och window.height måste vara större än 0 (är {}x{})",
            manifest.window.width,
            manifest.window.height
        );
        if let Some(font) = &manifest.ui_font {
            anyhow::ensure!(
                !font.trim().is_empty(),
                "{MANIFEST_FILE}: ui_font är tom (utelämna fältet för motorns typsnitt)"
            );
        }
        for scheme in &manifest.net {
            anyhow::ensure!(
                NET_SCHEMES.contains(&scheme.as_str()),
                "{MANIFEST_FILE}: net: okänt schema {scheme:?} (tillåtna: {})",
                NET_SCHEMES.join(", ")
            );
        }
        Ok(manifest)
    }

    /// Får modulen använda schemat (`ws`, `https`, ...; skiftläget spelar ingen roll)?
    pub fn allows_scheme(&self, scheme: &str) -> bool {
        self.net.iter().any(|s| s.eq_ignore_ascii_case(scheme))
    }

    pub fn to_ron(&self) -> anyhow::Result<String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|err| anyhow::anyhow!("{MANIFEST_FILE}: {err}"))
    }

    /// Fönstrets titel: `window.title`, eller spelets namn när den är tom.
    pub fn window_title(&self) -> &str {
        if self.window.title.trim().is_empty() {
            &self.name
        } else {
            &self.window.title
        }
    }
}
