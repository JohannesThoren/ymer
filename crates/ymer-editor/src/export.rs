//! Export: turns a project into a release layout (runner + `game.pak`).

use crate::project::Project;
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::process::Command;
use ymer_pak::PakWriter;

/// The cargo target the game module is built for.
pub const WASM_TARGET: &str = "wasm32-unknown-unknown";

#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    /// An already built module. `None` builds it with [`build_module`].
    pub module: Option<PathBuf>,
}

/// Writes a deterministic `game.pak`: `game.ron`, the module (at the path the
/// manifest names), and everything under the scenes, textures and prefabs
/// directories. `project.ymer` is never included.
pub fn export_pak(project: &Project, module_wasm: &Path, out_pak: &Path) -> Result<()> {
    export_pak_with_scene(project, module_wasm, out_pak, None)
}

/// Like [`export_pak`], but `scene` (a path relative to the project root and
/// its RON text) replaces that file's content in the pak: play uses it for the
/// edited, possibly unsaved, scene.
pub fn export_pak_with_scene(
    project: &Project,
    module_wasm: &Path,
    out_pak: &Path,
    scene: Option<(&str, Vec<u8>)>,
) -> Result<()> {
    let manifest = project.game_manifest();
    let module = std::fs::read(module_wasm)
        .with_context(|| format!("cannot read the game module {}", module_wasm.display()))?;
    let mut pak = PakWriter::new();
    for dir in [&project.scenes_dir, &project.textures_dir, &project.prefabs_dir] {
        pak.add_dir(project.root(), &project.root().join(dir))
            .with_context(|| format!("cannot read assets in {dir}"))?;
    }
    if let Some((path, bytes)) = scene {
        pak.add(path, bytes);
    }
    // Added last so a stray asset can never shadow them.
    pak.add("game.ron", manifest.to_ron()?.into_bytes());
    pak.add(manifest.module.clone(), module);
    pak.write(out_pak)
        .with_context(|| format!("cannot write {}", out_pak.display()))?;
    Ok(())
}

/// Builds the project's cargo package for wasm32 and returns the `.wasm`.
pub fn build_module(project: &Project) -> Result<PathBuf> {
    let root = project.root();
    ensure!(
        root.join("Cargo.toml").is_file(),
        "{} has no Cargo.toml; the game module must be a cargo package (cdylib) in the project root",
        root.display()
    );
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(&cargo)
        .args(["build", "--release", "--target", WASM_TARGET])
        .current_dir(root)
        .output()
        .with_context(|| format!("cannot run {}", Path::new(&cargo).display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        let tail = lines[lines.len().saturating_sub(25)..].join("\n");
        bail!(
            "building the game module failed ({}); if the {WASM_TARGET} target is missing, run `rustup target add {WASM_TARGET}`\n{tail}",
            output.status
        );
    }
    find_module(root)
}

/// Finds the single `.wasm` directly in `<root>/target/wasm32-unknown-unknown/release`.
pub fn find_module(root: &Path) -> Result<PathBuf> {
    let dir = root.join("target").join(WASM_TARGET).join("release");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "wasm"))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    match found.len() {
        0 => bail!("no .wasm module found in {}; did the build produce a cdylib?", dir.display()),
        1 => Ok(found.remove(0)),
        _ => bail!(
            "found more than one .wasm module in {} ({}); remove the stale ones",
            dir.display(),
            found.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// Writes `<out_dir>/<name>[.exe]` (a copy of the runner) and `<out_dir>/game.pak`.
pub fn export_game(
    project: &Project,
    runner_exe: &Path,
    out_dir: &Path,
    options: &ExportOptions,
) -> Result<()> {
    export_game_with_scene(project, runner_exe, out_dir, options, None)
}

/// Like [`export_game`], with `scene` (path relative to the project root and
/// its RON text) replacing that file's content in the pak: the editor exports
/// the edited, possibly unsaved, scene like Play runs it.
pub fn export_game_with_scene(
    project: &Project,
    runner_exe: &Path,
    out_dir: &Path,
    options: &ExportOptions,
    scene: Option<(&str, Vec<u8>)>,
) -> Result<()> {
    ensure!(
        runner_exe.is_file(),
        "runner executable not found: {} (pass one with --runner)",
        runner_exe.display()
    );
    let module = match &options.module {
        Some(path) => path.clone(),
        None => build_module(project)?,
    };
    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("cannot create {}", out_dir.display()))?;
    export_pak_with_scene(project, &module, &out_dir.join("game.pak"), scene)?;
    let file_name: String = project
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' })
        .collect();
    let exe = out_dir.join(if cfg!(windows) { format!("{file_name}.exe") } else { file_name });
    // `fs::copy` keeps the permission bits, so the executable bit survives.
    std::fs::copy(runner_exe, &exe)
        .with_context(|| format!("cannot copy the runner to {}", exe.display()))?;
    Ok(())
}
