//! Spelarens inställningar: upplösning, fönsterläge, vsync och gränssnittsskala.
//!
//! Modellen och lagringen är rena och testas utan fönster. `Settings::apply` är den enda delen
//! som rör ett riktigt fönster. Lagring: en RON-fil på native ([`FileStore`]), `localStorage`
//! på webben ([`LocalStorageStore`]). Trasig eller saknad data ger standardvärden – ett spel ska
//! aldrig vägra starta för att en inställningsfil är skadad.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const MIN_RESOLUTION: (u32, u32) = (640, 360);
const UI_SCALE_RANGE: (f32, f32) = (0.5, 3.0);

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMode {
    #[default]
    Windowed,
    /// Kantlöst fullskärmsläge på aktuell skärm.
    Fullscreen,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub window_mode: WindowMode,
    /// Fönstrets storlek i fysiska pixlar när läget är `Windowed`.
    pub resolution: (u32, u32),
    pub vsync: bool,
    /// Multipliceras med skärmens skalfaktor för allt som ritas av `ymer-ui`.
    pub ui_scale: f32,
    /// Id:n (filnamn) på de mods spelaren slagit på i launchern. Nya mods börjar avstängda.
    pub enabled_mods: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            window_mode: WindowMode::Windowed,
            resolution: (1280, 720),
            vsync: true,
            ui_scale: 1.0,
            enabled_mods: Vec::new(),
        }
    }
}

impl Settings {
    /// Rättar värden som inte går att använda: för liten upplösning, skala utanför intervallet
    /// eller NaN.
    pub fn sanitized(mut self) -> Self {
        self.resolution.0 = self.resolution.0.max(MIN_RESOLUTION.0);
        self.resolution.1 = self.resolution.1.max(MIN_RESOLUTION.1);
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(UI_SCALE_RANGE.0, UI_SCALE_RANGE.1)
        } else {
            Settings::default().ui_scale
        };
        self
    }

    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).unwrap_or_default()
    }

    /// Läser inställningar ur text. Fält som saknas får standardvärde, text som inte går att
    /// läsa ger hela standarduppsättningen. Resultatet är alltid sanerat.
    pub fn from_ron(text: &str) -> Self {
        ron::from_str::<Settings>(text)
            .unwrap_or_default()
            .sanitized()
    }

    /// Lägger inställningarna på fönstret och renderaren. Ändringar tar effekt direkt.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn apply(&self, window: &winit::window::Window, renderer: &mut ymer_render::Renderer) {
        use winit::dpi::PhysicalSize;
        use winit::window::Fullscreen;
        match self.window_mode {
            WindowMode::Fullscreen => {
                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
            }
            WindowMode::Windowed => {
                window.set_fullscreen(None);
                let _ = window
                    .request_inner_size(PhysicalSize::new(self.resolution.0, self.resolution.1));
            }
        }
        renderer.set_vsync(self.vsync);
    }

    /// På webben styr sidan canvasens storlek; bara vsync gäller här.
    #[cfg(target_arch = "wasm32")]
    pub fn apply_renderer(&self, renderer: &mut ymer_render::Renderer) {
        renderer.set_vsync(self.vsync);
    }
}

/// Var inställningarna bor.
pub trait SettingsStore {
    /// Alltid giltiga inställningar; standardvärden om inget (läsbart) finns sparat.
    fn load(&self) -> Settings;
    fn save(&self, settings: &Settings) -> Result<(), String>;
}

/// RON-fil på disk; mappar skapas vid första sparningen.
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }
}

impl SettingsStore for FileStore {
    fn load(&self) -> Settings {
        std::fs::read_to_string(&self.path)
            .map(|text| Settings::from_ron(&text))
            .unwrap_or_default()
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&self.path, settings.to_ron())
            .map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

/// `localStorage` under en nyckel (webben).
#[cfg(target_arch = "wasm32")]
pub struct LocalStorageStore {
    key: String,
}

#[cfg(target_arch = "wasm32")]
impl LocalStorageStore {
    pub fn new(key: impl Into<String>) -> Self {
        Self { key: key.into() }
    }

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
}

#[cfg(target_arch = "wasm32")]
impl SettingsStore for LocalStorageStore {
    fn load(&self) -> Settings {
        Self::storage()
            .and_then(|s| s.get_item(&self.key).ok().flatten())
            .map(|text| Settings::from_ron(&text))
            .unwrap_or_default()
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        Self::storage()
            .ok_or_else(|| "localStorage är inte tillgängligt".to_string())?
            .set_item(&self.key, &settings.to_ron())
            .map_err(|e| format!("{e:?}"))
    }
}
