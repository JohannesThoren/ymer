//! The project's own files as the editor sees them: what the Project panel
//! lists, and the asset source the scene view and the previews read from.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_pak::LooseFiles;
use ymer_runtime::platform::Platform;

use crate::project::Project;

/// What the Project panel lists. Paths are relative to the project root, with `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFiles {
    pub scenes: Vec<String>,
    pub uis: Vec<String>,
    pub images: Vec<String>,
    pub mods: Vec<ModRow>,
}

/// One mod in the project's `mods/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModRow {
    /// The mod's id, or the folder or file name of one that cannot be read.
    pub id: String,
    /// A line about it: name, version, code or data only, or what is wrong.
    pub about: String,
}

impl ProjectFiles {
    pub fn scan(project: &Project) -> Self {
        let source = GameFiles::new(project);
        Self {
            scenes: source.list("", "scene"),
            uis: source.list("", "ui"),
            images: source.list("", "png"),
            mods: mod_paths(project.root())
                .iter()
                .map(|(name, path)| match read_mod(path) {
                    Ok(pack) => ModRow {
                        id: pack.manifest.id.clone(),
                        about: format!(
                            "{} {}, {}, {} files",
                            pack.manifest.name,
                            pack.manifest.version,
                            match &pack.manifest.module {
                                Some(module) => format!("code in {module}"),
                                None => "data only".to_string(),
                            },
                            pack.files.len()
                        ),
                    },
                    Err(err) => ModRow {
                        id: name.clone(),
                        about: format!("cannot be read: {err}"),
                    },
                })
                .collect(),
        }
    }
}

/// The mods in `<root>/mods`: every folder with a `mod.json` and every `.pak`, by
/// file name.
pub(super) fn mod_paths(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(read) = std::fs::read_dir(root.join("mods")) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = read
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(_, path)| {
            if path.is_dir() {
                path.join("mod.json").is_file()
            } else {
                path.extension().is_some_and(|e| e == "pak")
            }
        })
        .collect();
    found.sort();
    found
}

pub(super) fn read_mod(path: &Path) -> Result<ModPack, String> {
    if path.is_dir() {
        ModPack::from_dir(path)
    } else {
        ModPack::from_pak_file(path)
    }
    .map_err(|e| e.to_string())
}

/// The platform whose own variant `path` is (`scenes/platform/3ds/run.scene`).
pub(super) fn platform_of(path: &str) -> Platform {
    let platform = Platform::Nintendo3ds;
    let dir = platform.name().map(|n| format!("platform/{n}/"));
    let is_variant = dir.is_some_and(|dir| {
        path.starts_with(&dir)
            || path
                .split_once('/')
                .is_some_and(|(_, r)| r.starts_with(&dir))
    });
    if is_variant {
        platform
    } else {
        Platform::Native
    }
}

/// The files an exported game has: those under the scenes, textures and prefabs
/// directories. Nothing else in the project root (build output, tools) is listed
/// or read, so a picture that shows here also shows in the game.
pub(super) struct GameFiles {
    files: LooseFiles,
    dirs: BTreeSet<String>,
}

impl GameFiles {
    pub fn new(project: &Project) -> Self {
        let dirs = [
            &project.scenes_dir,
            &project.textures_dir,
            &project.prefabs_dir,
        ];
        Self {
            files: LooseFiles::new(project.root()),
            dirs: dirs
                .iter()
                .map(|d| {
                    let parts: Vec<&str> = d
                        .split('/')
                        .filter(|p| !p.is_empty() && *p != ".")
                        .collect();
                    parts.join("/") + "/"
                })
                .collect(),
        }
    }

    /// The files as `platform` sees them: its own variants first.
    pub fn for_platform(project: &Project, platform: Platform) -> Arc<dyn AssetSource> {
        platform.assets(Arc::new(Self::new(project)))
    }

    fn holds(&self, path: &str) -> bool {
        self.dirs.iter().any(|d| path.starts_with(d.as_str()))
    }
}

impl AssetSource for GameFiles {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        if !self.holds(path) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{path} is not in the game's directories"),
            ));
        }
        self.files.read(path)
    }

    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        let found: BTreeSet<String> = self
            .dirs
            .iter()
            .flat_map(|dir| self.files.list(dir, extension))
            .filter(|p| p.starts_with(prefix))
            .collect();
        found.into_iter().collect()
    }

    fn exists(&self, path: &str) -> bool {
        self.holds(path) && self.files.exists(path)
    }
}
