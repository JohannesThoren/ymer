//! The `project.ymer` file: the editor's own project description.
//!
//! The runtime never reads this file; export turns it into a `game.ron`
//! manifest through [`Project::game_manifest`].

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use ymer_runtime::manifest::GameManifest;

pub const PROJECT_FILE: &str = "project.ymer";
/// The `project.ymer` format version this editor understands.
pub const FORMAT: u32 = 1;
pub const DEFAULT_START_SCENE: &str = "scenes/main.scene";
/// The pak file export writes next to the executable.
pub const PAK_FILE: &str = "game.pak";
pub const DEFAULT_GAME_MODULE: &str = "build/game.wasm";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Game {
    /// Path of the `wasm32` game module, relative to the project root.
    pub module: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    pub ymer_version: String,
    pub start_scene: String,
    pub scenes_dir: String,
    pub textures_dir: String,
    pub prefabs_dir: String,
    pub game: Option<Game>,
    /// Project root on disk; not part of the file.
    #[serde(skip)]
    root: PathBuf,
}

impl Project {
    fn new(root: &Path, name: &str) -> Self {
        Self {
            format: FORMAT,
            name: name.to_string(),
            ymer_version: env!("CARGO_PKG_VERSION").to_string(),
            start_scene: DEFAULT_START_SCENE.to_string(),
            scenes_dir: "scenes".to_string(),
            textures_dir: "textures".to_string(),
            prefabs_dir: "prefabs".to_string(),
            game: Some(Game {
                module: DEFAULT_GAME_MODULE.to_string(),
            }),
            root: root.to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Creates a new project in `root` (which must not exist or be empty).
    pub fn create(root: &Path, name: &str) -> Result<Self> {
        ensure!(
            !name.trim().is_empty(),
            "the project name must not be empty"
        );
        if root.exists() {
            ensure!(
                root.is_dir(),
                "{} exists and is not a directory",
                root.display()
            );
            let empty = std::fs::read_dir(root)?.next().is_none();
            ensure!(
                empty,
                "{} is not empty; use `ymer init` inside it to add {PROJECT_FILE}",
                root.display()
            );
        }
        let project = Self::new(root, name.trim());
        for dir in [
            &project.scenes_dir,
            &project.textures_dir,
            &project.prefabs_dir,
        ] {
            let path = root.join(dir);
            std::fs::create_dir_all(&path)
                .with_context(|| format!("cannot create {}", path.display()))?;
        }
        let scene_path = root.join(&project.start_scene);
        ymer_scene::Scene::default()
            .save(&scene_path)
            .with_context(|| format!("cannot write {}", scene_path.display()))?;
        scaffold_module(root, name.trim())?;
        project.save()?;
        Ok(project)
    }

    /// Adds `project.ymer` to an existing directory. Never overwrites an
    /// existing `project.ymer` and does not touch any other file.
    pub fn init(root: &Path) -> Result<Self> {
        ensure!(root.is_dir(), "{} is not a directory", root.display());
        let file = root.join(PROJECT_FILE);
        ensure!(
            !file.exists(),
            "{} already exists; this directory is already a Ymer project",
            file.display()
        );
        let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let name = canonical
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.trim().is_empty())
            .context("cannot derive a project name from this directory")?;
        let project = Self::new(root, &name);
        project.save()?;
        Ok(project)
    }

    /// Reads and validates `<root>/project.ymer`.
    pub fn open(root: &Path) -> Result<Self> {
        let file = root.join(PROJECT_FILE);
        if !file.is_file() {
            bail!(
                "{} not found; run `ymer init` in {} to make it a Ymer project",
                file.display(),
                root.display()
            );
        }
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        // Peek at the version first so a newer file with a changed layout
        // still gets the version error instead of a parse error.
        #[derive(Deserialize)]
        #[serde(rename = "Project")]
        struct Head {
            format: u32,
        }
        if let Ok(head) = ron::from_str::<Head>(&text) {
            ensure!(
                head.format <= FORMAT,
                "{}: format {} is newer than this editor supports (format {FORMAT}); update Ymer",
                file.display(),
                head.format
            );
            ensure!(
                head.format == FORMAT,
                "{}: unsupported format {} (this editor reads format {FORMAT})",
                file.display(),
                head.format
            );
        }
        let mut project: Self =
            ron::from_str(&text).map_err(|err| anyhow::anyhow!("{}: {err}", file.display()))?;
        project.root = root.to_path_buf();
        project
            .validate()
            .map_err(|err| anyhow::anyhow!("{}: {err}", file.display()))?;
        Ok(project)
    }

    fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), "name must not be empty");
        let file_name = exe_file_name(&self.name);
        ensure!(
            file_name != "." && file_name != "..",
            "name {:?} cannot name the exported executable",
            self.name
        );
        ensure!(
            !file_name.eq_ignore_ascii_case(PAK_FILE),
            "name {:?} would make the exported executable collide with {PAK_FILE}",
            self.name
        );
        let mut paths = vec![
            ("start_scene", &self.start_scene),
            ("scenes_dir", &self.scenes_dir),
            ("textures_dir", &self.textures_dir),
            ("prefabs_dir", &self.prefabs_dir),
        ];
        if let Some(game) = &self.game {
            paths.push(("game.module", &game.module));
        }
        for (field, value) in paths {
            check_relative(field, value)?;
        }
        Ok(())
    }

    /// Writes `project.ymer` in the project root.
    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let config = ron::ser::PrettyConfig::new()
            .struct_names(true)
            .indentor("    ");
        let text = ron::ser::to_string_pretty(self, config)?;
        let file = self.root.join(PROJECT_FILE);
        std::fs::write(&file, text + "\n")
            .with_context(|| format!("cannot write {}", file.display()))
    }

    /// Where `game.module` lives on disk; `None` without a game module.
    pub fn module_file(&self) -> Option<PathBuf> {
        self.game.as_ref().map(|game| self.root.join(&game.module))
    }

    /// The directory of the module's cargo package, where Build runs cargo.
    ///
    /// When `game.module` lies directly in a directory named `build`, the
    /// package is that directory's parent (`module/build/askr_module.wasm`
    /// is built from `module/`, `build/game.wasm` from the project root).
    /// Otherwise, and without a game module, it is the project root.
    pub fn module_crate_dir(&self) -> PathBuf {
        let Some(game) = &self.game else {
            return self.root.clone();
        };
        let parts: Vec<&str> = game
            .module
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        match parts.as_slice() {
            [crate_dir @ .., "build", _file] => crate_dir
                .iter()
                .fold(self.root.clone(), |dir, part| dir.join(part)),
            _ => self.root.clone(),
        }
    }

    /// The manifest export and Play write as `game.ron`: a `game.ron` in the
    /// project root is the template (window, texture filter, clear colour, UI
    /// font, net), with `name`, `module` and `start_scene` taken from
    /// `project.ymer`. Without one it is [`game_manifest`](Self::game_manifest).
    pub fn export_manifest(&self) -> Result<GameManifest> {
        let plain = self.game_manifest();
        let file = self.root.join(ymer_runtime::manifest::MANIFEST_FILE);
        if !file.is_file() {
            return Ok(plain);
        }
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        let mut manifest = GameManifest::from_ron(&text)
            .with_context(|| format!("{} (the game.ron template)", file.display()))?;
        manifest.name = plain.name;
        manifest.module = plain.module;
        manifest.start_scene = plain.start_scene;
        Ok(manifest)
    }

    /// The `game.ron` manifest for export. The module is referenced by its
    /// file name, since that is where it ends up inside the pak.
    pub fn game_manifest(&self) -> GameManifest {
        let module = self
            .game
            .as_ref()
            .and_then(|game| game.module.rsplit('/').next())
            .filter(|name| !name.is_empty())
            .unwrap_or("game.wasm")
            .to_string();
        GameManifest::new(self.name.clone(), module, self.start_scene.clone())
    }
}

/// The file name export gives the runner copy (without `.exe`): the project
/// name with characters other than letters, digits, `-`, `_`, `.` and space
/// replaced by `_`.
pub fn exe_file_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Paths in the file are relative, use '/' and stay inside the project.
fn check_relative(field: &str, value: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{field} must not be empty");
    ensure!(
        !value.contains('\\'),
        "{field} must use '/' as separator (got {value:?})"
    );
    ensure!(
        !value.starts_with('/') && !value.contains(':'),
        "{field} must be a relative path (got {value:?})"
    );
    ensure!(
        value.split('/').any(|part| !part.is_empty() && part != "."),
        "{field} must name a path inside the project, not the project root itself (got {value:?})"
    );
    ensure!(
        !value.split('/').any(|part| part == ".."),
        "{field} must stay inside the project (got {value:?})"
    );
    Ok(())
}

/// Where a new game module finds `ymer-core`: the engine checkout this editor
/// was built from when it still exists, otherwise the public repository.
fn ymer_core_dependency() -> String {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ymer-core");
    if local.join("Cargo.toml").is_file()
        && let Ok(path) = local.canonicalize()
    {
        return format!(
            "{{ path = '{}', default-features = false, features = [\"guest\"] }}",
            path.display()
        );
    }
    "{ git = \"https://github.com/JohannesThoren/ymer\", branch = \"ymer-2\", default-features = false, features = [\"guest\"] }"
        .to_string()
}

/// A cargo package name for a project name (`My Game` becomes `my-game`).
fn package_name(name: &str) -> String {
    let slug: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    match slug.chars().next() {
        None => "game".to_string(),
        Some(c) if c.is_ascii_digit() => format!("game-{slug}"),
        Some(_) => slug,
    }
}

/// Writes a standalone game module (`Cargo.toml`, `src/lib.rs`, `.gitignore`)
/// into `root`. Refuses when `Cargo.toml` exists and never overwrites a file;
/// returns the files it wrote.
pub fn scaffold_module(root: &Path, name: &str) -> Result<Vec<PathBuf>> {
    let manifest = root.join("Cargo.toml");
    ensure!(
        !manifest.exists(),
        "{} already exists; this project already has a game module",
        manifest.display()
    );
    let files = [
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                 # Standalone package: built for wasm32 by itself, not part of a parent workspace.\n[workspace]\n\n\
                 [lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nymer-core = {}\n\n\
                 [profile.release]\nopt-level = \"s\"\nlto = true\ncodegen-units = 1\npanic = \"abort\"\nstrip = true\n",
                package_name(name),
                ymer_core_dependency()
            ),
        ),
        ("src/lib.rs", MODULE_LIB.to_string()),
        (".gitignore", "/target\n/build\n".to_string()),
    ];
    let mut written = Vec::new();
    for (rel, text) in files {
        let path = root.join(rel);
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

const MODULE_LIB: &str = r##"//! The game module: components and systems, written as ordinary Rust.
//! Build it in the editor (Code, then Build), then add the component to
//! entities in the Scene view.

use ymer_core::guest::{FieldType, ModuleBuilder};

ymer_core::declare_module!(init);

fn init(m: &mut ModuleBuilder) {
    m.component("Counter", &[("value", FieldType::F32)], r#"{"value":0.0}"#);

    // Adds the elapsed time to every Counter each frame.
    m.system(0, "count", &["Counter"], &["Counter"], |dt, rows| {
        let value = rows.field("Counter", "value");
        for r in 0..rows.len() {
            let v = rows.get_f32(r, value);
            rows.set_f32(r, value, v + dt);
        }
    });
}
"##;
