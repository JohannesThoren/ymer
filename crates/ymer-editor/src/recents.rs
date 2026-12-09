//! The list of recently opened projects, kept in a small text file in the
//! operating system's config directory (one project directory per line, most
//! recent first).
//!
//! The file location is injected, so tests use a temporary directory; the
//! real location comes from [`default_file`], which only reads environment
//! variables (`XDG_CONFIG_HOME`, `HOME`, `APPDATA`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::project::PROJECT_FILE;

/// The most entries kept.
pub const MAX_RECENTS: usize = 10;

/// The directory and file name under the config directory.
const APP_DIR: &str = "ymer";
const FILE_NAME: &str = "recent-projects.txt";

#[derive(Debug, Clone, Default)]
pub struct Recents {
    file: Option<PathBuf>,
    entries: Vec<PathBuf>,
}

impl Recents {
    /// A list that is never written to disk (tests, and when there is no config directory).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Reads `file`. A missing or unreadable file gives an empty list, and
    /// projects that no longer exist are dropped. Later changes are saved to `file`.
    pub fn load(file: &Path) -> Self {
        let mut recents = Self {
            file: Some(file.to_path_buf()),
            entries: Vec::new(),
        };
        if let Ok(text) = std::fs::read_to_string(file) {
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let path = PathBuf::from(line);
                if !recents.entries.contains(&path) {
                    recents.entries.push(path);
                }
            }
        }
        recents.entries.truncate(MAX_RECENTS);
        recents.prune_missing();
        recents
    }

    /// The projects, most recent first.
    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Puts the project at `root` first (no duplicates, at most [`MAX_RECENTS`])
    /// and saves. A failing save keeps the list in memory.
    pub fn add(&mut self, root: &Path) {
        let root = root.to_path_buf();
        self.entries.retain(|p| *p != root);
        self.entries.insert(0, root);
        self.entries.truncate(MAX_RECENTS);
        let _ = self.save();
    }

    /// Drops entries whose `project.ymer` is gone. Returns whether any went.
    pub fn prune_missing(&mut self) -> bool {
        let before = self.entries.len();
        self.entries.retain(|p| p.join(PROJECT_FILE).is_file());
        self.entries.len() != before
    }

    /// Writes the list to its file (does nothing for an in-memory list).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = String::new();
        for path in &self.entries {
            text.push_str(&path.to_string_lossy());
            text.push('\n');
        }
        std::fs::write(file, text)
    }
}

/// The recents file for the running system, if a config directory can be found.
pub fn default_file() -> Option<PathBuf> {
    config_file_from(std::env::consts::OS, |key| std::env::var_os(key))
}

/// Where the list lives for operating system `os` (`std::env::consts::OS`),
/// given a way to read environment variables. Empty variables count as unset.
pub fn config_file_from(os: &str, get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    Some(config_dir_from(os, get)?.join(FILE_NAME))
}

/// The editor's own directory under the config directory (`.../ymer`), where
/// the recent list and the [settings](crate::settings) live.
pub fn config_dir_from(os: &str, get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |key: &str| get(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = match os {
        "windows" => var("APPDATA")?,
        "macos" => var("HOME")?.join("Library/Application Support"),
        _ => match var("XDG_CONFIG_HOME") {
            Some(dir) => dir,
            None => var("HOME")?.join(".config"),
        },
    };
    Some(base.join(APP_DIR))
}
