use std::fs;
use std::path::Path;
use ymer_core::AssetSource;
use ymer_editor::cli;
use ymer_editor::export::{ExportOptions, build_module, export_game, export_pak, find_module};
use ymer_editor::project::Project;
use ymer_pak::PakArchive;
use ymer_runtime::manifest::GameManifest;

const WASM: &[u8] = b"\0asm\x01\0\0\0";

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn setup() -> (tempfile::TempDir, Project, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("demo");
    let project = Project::create(&root, "Demo").unwrap();
    let module = dir.path().join("module.wasm");
    fs::write(&module, WASM).unwrap();
    (dir, project, module)
}

#[test]
fn pak_contains_manifest_module_scenes_and_assets_but_not_project_file() {
    let (dir, project, module) = setup();
    let root = project.root().to_path_buf();
    fs::write(root.join("textures/hero.png"), b"png").unwrap();
    fs::create_dir_all(root.join("textures/ui")).unwrap();
    fs::write(root.join("textures/ui/btn.png"), b"btn").unwrap();
    fs::write(root.join("prefabs/orc.prefab"), b"orc").unwrap();
    fs::write(root.join("scenes/second.scene"), b"s").unwrap();
    let out = dir.path().join("game.pak");
    export_pak(&project, &module, &out).unwrap();

    let pak = PakArchive::open(&out).unwrap();
    let manifest =
        GameManifest::from_ron(&String::from_utf8(pak.read("game.ron").unwrap()).unwrap()).unwrap();
    assert_eq!(manifest, project.game_manifest());
    assert_eq!(pak.read(&manifest.module).unwrap(), WASM);
    assert!(pak.exists("scenes/main.scene"));
    assert!(pak.exists("scenes/second.scene"));
    assert_eq!(pak.read("textures/ui/btn.png").unwrap(), b"btn");
    assert_eq!(pak.read("textures/hero.png").unwrap(), b"png");
    assert_eq!(pak.read("prefabs/orc.prefab").unwrap(), b"orc");
    assert!(!pak.exists("project.ymer"));
    assert!(pak.paths().all(|p| !p.contains('\\')));
}

#[test]
fn pak_output_is_deterministic() {
    let (dir, project, module) = setup();
    let a = dir.path().join("a.pak");
    let b = dir.path().join("sub/b.pak");
    export_pak(&project, &module, &a).unwrap();
    export_pak(&project, &module, &b).unwrap();
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
}

#[test]
fn pak_fails_clearly_when_module_missing() {
    let (dir, project, _) = setup();
    let err = export_pak(
        &project,
        &dir.path().join("nope.wasm"),
        &dir.path().join("o.pak"),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("nope.wasm"), "{err}");
}

#[test]
fn export_game_writes_runner_copy_and_pak_without_mods_dir() {
    let (dir, project, module) = setup();
    let runner = dir.path().join("ymer-runner");
    fs::write(&runner, b"#!runner").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = dir.path().join("out");
    export_game(
        &project,
        &runner,
        &out,
        &ExportOptions {
            module: Some(module),
        },
    )
    .unwrap();
    let exe = out.join(if cfg!(windows) { "Demo.exe" } else { "Demo" });
    assert_eq!(fs::read(&exe).unwrap(), b"#!runner");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(fs::metadata(&exe).unwrap().permissions().mode() & 0o111 != 0);
    }
    assert!(PakArchive::open(out.join("game.pak")).is_ok());
    assert!(!out.join("mods").exists());
}

#[test]
fn export_game_rejects_missing_runner() {
    let (dir, project, module) = setup();
    let err = export_game(
        &project,
        &dir.path().join("none"),
        &dir.path().join("out"),
        &ExportOptions {
            module: Some(module),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("runner"), "{err}");
}

#[test]
fn build_module_without_cargo_toml_fails_clearly() {
    let (_dir, project, _) = setup();
    // `Project::create` scaffolds a module; take it away.
    fs::remove_file(project.root().join("Cargo.toml")).unwrap();
    let err = build_module(&project).unwrap_err().to_string();
    assert!(err.contains("Cargo.toml"), "{err}");
}

#[test]
fn find_module_picks_the_wasm_outside_deps() {
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join("target/wasm32-unknown-unknown/release");
    fs::create_dir_all(release.join("deps")).unwrap();
    assert!(
        find_module(dir.path())
            .unwrap_err()
            .to_string()
            .contains("no .wasm")
    );
    fs::write(release.join("deps/game-abc.wasm"), WASM).unwrap();
    assert!(find_module(dir.path()).is_err());
    fs::write(release.join("game.wasm"), WASM).unwrap();
    assert_eq!(find_module(dir.path()).unwrap(), release.join("game.wasm"));
    fs::write(release.join("other.wasm"), WASM).unwrap();
    assert!(
        find_module(dir.path())
            .unwrap_err()
            .to_string()
            .contains("more than one")
    );
}

#[test]
fn cli_export_errors() {
    let (dir, project, module) = setup();
    let root = project.root();
    // No runner next to the test binary.
    let err = cli::run(&args(&["export"]), root).unwrap_err().to_string();
    assert!(err.contains("--runner"), "{err}");
    // Missing runner file.
    let err = cli::run(&args(&["export", "--runner", "nope"]), root)
        .unwrap_err()
        .to_string();
    assert!(err.contains("nope"), "{err}");
    // Missing flag value / unknown flag.
    let err = cli::run(&args(&["export", "--out"]), root)
        .unwrap_err()
        .to_string();
    assert!(err.contains("--out"), "{err}");
    let err = cli::run(&args(&["export", "--bogus"]), root)
        .unwrap_err()
        .to_string();
    assert!(err.contains("--bogus"), "{err}");
    // Build step fails without Cargo.toml (`Project::create` scaffolded one).
    fs::remove_file(root.join("Cargo.toml")).unwrap();
    let runner = dir.path().join("r");
    fs::write(&runner, b"r").unwrap();
    let err = cli::run(
        &args(&["export", "--runner", runner.to_str().unwrap()]),
        root,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("Cargo.toml"), "{err}");
    // Outside a project.
    let err = cli::run(&args(&["export"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("project.ymer"), "{err}");
    // Success with a prebuilt module.
    let out = cli::run(
        &args(&[
            "export",
            "--runner",
            runner.to_str().unwrap(),
            "--module",
            module.to_str().unwrap(),
            "--out",
            "dist",
        ]),
        root,
    )
    .unwrap();
    assert!(out.contains("dist"), "{out}");
    assert!(Path::new(&root.join("dist/game.pak")).is_file());
}

// ---- The module crate beside a `build/` directory (Askr's `module/`).

fn fake_cargo_output(manifest: &Path, wasm: &Path) -> std::process::Output {
    use std::os::unix::process::ExitStatusExt;
    let line = serde_json::json!({
        "reason": "compiler-artifact",
        "manifest_path": manifest,
        "target": {"kind": ["cdylib"]},
        "filenames": [wasm],
    });
    std::process::Output {
        status: std::process::ExitStatus::from_raw(0),
        stdout: format!("{line}\n").into_bytes(),
        stderr: Vec::new(),
    }
}

fn askr_like() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("askr");
    let mut project = Project::create(&root, "Askr").unwrap();
    project.game = Some(ymer_editor::project::Game {
        module: "module/build/askr_module.wasm".into(),
    });
    project.save().unwrap();
    fs::create_dir_all(root.join("module/src")).unwrap();
    fs::write(
        root.join("module/Cargo.toml"),
        "[package]\nname = \"askr-module\"\n",
    )
    .unwrap();
    (dir, project)
}

#[test]
fn build_module_runs_cargo_in_the_module_crate_and_copies_the_wasm_to_the_module_path() {
    let (dir, project) = askr_like();
    let crate_dir = project.root().join("module");
    let built = dir
        .path()
        .join("target/wasm32-unknown-unknown/release/askr_module.wasm");
    fs::create_dir_all(built.parent().unwrap()).unwrap();
    fs::write(&built, WASM).unwrap();
    let seen = std::cell::RefCell::new(None);
    let run = |at: &Path| {
        *seen.borrow_mut() = Some(at.to_path_buf());
        Ok(fake_cargo_output(&at.join("Cargo.toml"), &built))
    };
    let module = ymer_editor::export::build_module_with(&project, &run).unwrap();
    assert_eq!(seen.borrow().as_deref(), Some(crate_dir.as_path()));
    let expected = project.root().join("module/build/askr_module.wasm");
    assert_eq!(module, expected);
    assert_eq!(fs::read(&expected).unwrap(), WASM);
}

#[test]
fn build_module_names_the_module_crate_when_its_cargo_toml_is_missing() {
    let (_dir, project) = askr_like();
    fs::remove_file(project.root().join("module/Cargo.toml")).unwrap();
    let run = |_: &Path| -> std::io::Result<std::process::Output> { panic!("cargo must not run") };
    let err = format!(
        "{:#}",
        ymer_editor::export::build_module_with(&project, &run).unwrap_err()
    );
    assert!(
        err.contains("module") && err.contains("Cargo.toml"),
        "{err}"
    );
}

#[test]
fn the_pak_uses_the_root_game_ron_as_its_manifest_template() {
    let (dir, project, module) = setup();
    fs::write(
        project.root().join("game.ron"),
        "GameManifest(format: 1, name: \"x\", module: \"x.wasm\", start_scene: \"x\", texture_filter: Nearest)",
    )
    .unwrap();
    let pak = dir.path().join("out.pak");
    export_pak(&project, &module, &pak).unwrap();
    let archive = PakArchive::open(&pak).unwrap();
    let manifest = GameManifest::from_ron(&archive.read_to_string("game.ron").unwrap()).unwrap();
    assert_eq!(manifest.name, "Demo");
    assert_eq!(manifest.module, "game.wasm");
    assert_eq!(
        manifest.texture_filter,
        ymer_runtime::manifest::TextureFilter::Nearest
    );
}
