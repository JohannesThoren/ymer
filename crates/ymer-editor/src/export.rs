//! Export: turns a project into a release layout (runner + `game.pak`).

use crate::project::{PAK_FILE, Project, exe_file_name};
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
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
    check_start_scene(project)?;
    let manifest = project.game_manifest();
    let module = std::fs::read(module_wasm)
        .with_context(|| format!("cannot read the game module {}", module_wasm.display()))?;
    let mut pak = PakWriter::new();
    for dir in [
        &project.scenes_dir,
        &project.textures_dir,
        &project.prefabs_dir,
    ] {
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

/// Runs `cargo build --release --target wasm32-unknown-unknown --message-format=json`
/// in `root`. Honours `$CARGO`.
pub fn run_cargo_build(root: &Path) -> std::io::Result<Output> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    Command::new(&cargo)
        .args([
            "build",
            "--release",
            "--target",
            WASM_TARGET,
            "--message-format=json",
        ])
        .current_dir(root)
        .output()
}

/// The `.wasm` of the package whose manifest is `manifest`, from cargo's
/// `--message-format=json` lines: the last `compiler-artifact` message that
/// names it and lists a file ending in `.wasm`. Cargo reports where it put the
/// file, so `CARGO_TARGET_DIR`, `build.target-dir` and workspaces need no
/// guessing. When no artifact matches the manifest (a virtual workspace root),
/// a single `cdylib` `.wasm` artifact is accepted. Other lines are ignored.
pub fn parse_wasm_artifact(output: &str, manifest: &Path) -> Option<PathBuf> {
    let norm = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let manifest = norm(manifest);
    let mut matching = None;
    let mut cdylibs: Vec<PathBuf> = Vec::new();
    for line in output.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value["reason"] != "compiler-artifact" {
            continue;
        }
        // Prefer the copy cargo links into `release/` over the one in `deps/`.
        let wasms: Vec<PathBuf> = value["filenames"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|n| n.as_str())
                    .filter(|n| n.ends_with(".wasm"))
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let Some(wasm) = wasms
            .iter()
            .find(|p| {
                p.parent()
                    .and_then(Path::file_name)
                    .is_none_or(|d| d != "deps")
            })
            .or(wasms.first())
            .cloned()
        else {
            continue;
        };
        if value["manifest_path"]
            .as_str()
            .is_some_and(|m| norm(Path::new(m)) == manifest)
        {
            matching = Some(wasm);
        } else if value["target"]["kind"]
            .as_array()
            .is_some_and(|k| k.iter().any(|k| k == "cdylib"))
            && !cdylibs.contains(&wasm)
        {
            cdylibs.push(wasm);
        }
    }
    matching.or_else(|| {
        if cdylibs.len() == 1 {
            cdylibs.pop()
        } else {
            None
        }
    })
}

fn path_parts(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
}

/// The start scene must lie in a directory the pak includes, or the exported
/// game could not find it.
fn check_start_scene(project: &Project) -> Result<()> {
    let scene = path_parts(&project.start_scene);
    let inside = [
        &project.scenes_dir,
        &project.textures_dir,
        &project.prefabs_dir,
    ]
    .iter()
    .any(|dir| {
        let dir = path_parts(dir);
        scene.len() > dir.len() && scene.starts_with(&dir)
    });
    ensure!(
        inside,
        "start_scene {:?} is not inside the scenes, textures or prefabs directory, so it would not be in the exported game",
        project.start_scene
    );
    Ok(())
}

/// Builds the project's cargo package for wasm32 and returns the `.wasm`.
pub fn build_module(project: &Project) -> Result<PathBuf> {
    build_module_with(project, &run_cargo_build)
}

/// [`build_module`] with the cargo invocation injected (`run` gets the project
/// root and returns the command's output). The `.wasm` is the path cargo
/// reports in its JSON messages. Only when cargo cannot be started at all does
/// this fall back to [`find_module`], for an already built module.
pub fn build_module_with(
    project: &Project,
    run: &dyn Fn(&Path) -> std::io::Result<Output>,
) -> Result<PathBuf> {
    let root = project.root();
    ensure!(
        root.join("Cargo.toml").is_file(),
        "{} has no Cargo.toml; the game module must be a cargo package (cdylib) in the project root",
        root.display()
    );
    let output = match run(root) {
        Ok(output) => output,
        Err(err) => {
            if let Ok(found) = find_module(root) {
                return Ok(found);
            }
            return Err(err).context("cannot run cargo");
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        let tail = lines[lines.len().saturating_sub(25)..].join("\n");
        bail!(
            "building the game module failed ({}); if the {WASM_TARGET} target is missing, run `rustup target add {WASM_TARGET}`\n{tail}",
            output.status
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_wasm_artifact(&stdout, &root.join("Cargo.toml")).with_context(
        || "cargo built no .wasm module for this package; is its crate-type \"cdylib\"?",
    )
}

/// Finds the single `.wasm` directly in `<root>/target/wasm32-unknown-unknown/release`.
///
/// Only a fallback for an already built module when cargo cannot be run: it
/// assumes the default target directory, so it misses `CARGO_TARGET_DIR`,
/// `build.target-dir` and workspace builds, and refuses stale modules left by
/// a renamed crate. [`build_module`] asks cargo for the path instead.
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
        0 => bail!(
            "no .wasm module found in {}; did the build produce a cdylib?",
            dir.display()
        ),
        1 => Ok(found.remove(0)),
        _ => bail!(
            "found more than one .wasm module in {} ({}); remove the stale ones",
            dir.display(),
            found
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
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
    check_start_scene(project)?;
    let module = match &options.module {
        Some(path) => path.clone(),
        None => build_module(project)?,
    };
    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("cannot create {}", out_dir.display()))?;
    export_pak_with_scene(project, &module, &out_dir.join(PAK_FILE), scene)?;
    let file_name = exe_file_name(&project.name);
    let exe = out_dir.join(if cfg!(windows) {
        format!("{file_name}.exe")
    } else {
        file_name
    });
    // `fs::copy` keeps the permission bits, so the executable bit survives.
    std::fs::copy(runner_exe, &exe)
        .with_context(|| format!("cannot copy the runner to {}", exe.display()))?;
    Ok(())
}
