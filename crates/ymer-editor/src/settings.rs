//! The editor's small settings file and the UI scale rules.
//!
//! The only setting so far is the UI scale: `auto` (follow the window's scale
//! factor, which is what a high-DPI screen reports) or a fixed factor. It lives
//! in `settings.txt` next to the recent-projects list (see [`crate::recents`]),
//! as `key = value` lines; unknown keys and comments (`#`) are ignored, and an
//! unreadable or damaged file gives the defaults. The file location is
//! injected, so tests use a temporary directory.
//!
//! Where the scale comes from, strongest first: the `--scale` flag of
//! `ymer-editor`, the `YMER_UI_SCALE` environment variable, the settings file
//! (written by the Ctrl+= / Ctrl+- / Ctrl+0 zoom keys), and `auto`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::recents::config_dir_from;

/// The smallest and largest UI scale.
pub const MIN_SCALE: f32 = 0.5;
pub const MAX_SCALE: f32 = 4.0;
/// What one zoom key press changes the scale by.
pub const ZOOM_STEP: f32 = 0.25;
/// The environment variable that overrides the settings file.
pub const SCALE_ENV: &str = "YMER_UI_SCALE";

const FILE_NAME: &str = "settings.txt";

/// Forces a scale into [`MIN_SCALE`]..=[`MAX_SCALE`]; anything that is not a
/// number counts as 1.
pub fn clamp_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(MIN_SCALE, MAX_SCALE)
    } else {
        1.0
    }
}

/// How the UI scale is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ScaleSetting {
    /// The window's scale factor (the screen's DPI scaling).
    #[default]
    Auto,
    /// This factor, whatever the screen says.
    Fixed(f32),
}

impl ScaleSetting {
    /// The scale to use when the window reports `system`.
    pub fn effective(self, system: f32) -> f32 {
        match self {
            Self::Auto => clamp_scale(system),
            Self::Fixed(scale) => clamp_scale(scale),
        }
    }
}

/// Parses `auto` or a number (clamped to the allowed range). Anything else is
/// an error that says what is accepted.
pub fn parse_scale(text: &str) -> Result<ScaleSetting, String> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("auto") {
        return Ok(ScaleSetting::Auto);
    }
    match text.parse::<f32>() {
        Ok(value) if value.is_finite() => Ok(ScaleSetting::Fixed(clamp_scale(value))),
        _ => Err(format!(
            "invalid UI scale {text:?}: use a number from {MIN_SCALE} to {MAX_SCALE} (for example 1.5) or `auto`"
        )),
    }
}

/// The scale from the `YMER_UI_SCALE` variable: `None` when it is unset or
/// empty, an error naming the variable when it is invalid.
pub fn scale_from_env(
    get: impl Fn(&str) -> Option<OsString>,
) -> Result<Option<ScaleSetting>, String> {
    let Some(value) = get(SCALE_ENV).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    parse_scale(&value.to_string_lossy())
        .map(Some)
        .map_err(|err| format!("{SCALE_ENV}: {err}"))
}

/// `scale` one zoom step bigger: snapped to the quarter grid first, so a system
/// scale of 1.33 steps to 1.5. Stops at [`MAX_SCALE`].
pub fn zoom_in(scale: f32) -> f32 {
    zoom(scale, 1.0)
}

/// `scale` one zoom step smaller (see [`zoom_in`]). Stops at [`MIN_SCALE`].
pub fn zoom_out(scale: f32) -> f32 {
    zoom(scale, -1.0)
}

fn zoom(scale: f32, direction: f32) -> f32 {
    let steps = (clamp_scale(scale) / ZOOM_STEP).round() + direction;
    clamp_scale(steps * ZOOM_STEP)
}

/// The settings and where they are saved.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    file: Option<PathBuf>,
    pub scale: ScaleSetting,
}

impl Settings {
    /// Settings that are never written to disk (tests, no config directory).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Reads `file`; a missing, unreadable or damaged file gives the defaults
    /// (per line: a bad value keeps the default). Later [`save`](Self::save)s
    /// go to `file`.
    pub fn load(file: &Path) -> Self {
        let mut settings = Self {
            file: Some(file.to_path_buf()),
            scale: ScaleSetting::Auto,
        };
        if let Ok(text) = std::fs::read_to_string(file) {
            for line in text.lines().map(str::trim) {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                if key.trim() == "scale"
                    && let Ok(scale) = parse_scale(value)
                {
                    settings.scale = scale;
                }
            }
        }
        settings
    }

    /// Writes the settings (does nothing for an in-memory value).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let scale = match self.scale {
            ScaleSetting::Auto => "auto".to_string(),
            ScaleSetting::Fixed(scale) => format!("{scale}"),
        };
        std::fs::write(file, format!("# Ymer editor settings\nscale = {scale}\n"))
    }
}

/// The settings file for the running system, if a config directory is found.
pub fn default_file() -> Option<PathBuf> {
    config_file_from(std::env::consts::OS, |key| std::env::var_os(key))
}

/// Where the settings file lives: next to the recent-projects list.
pub fn config_file_from(os: &str, get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    Some(config_dir_from(os, get)?.join(FILE_NAME))
}
