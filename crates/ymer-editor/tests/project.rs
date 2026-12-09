use std::fs;
use ymer_editor::cli;
use ymer_editor::project::{Game, PROJECT_FILE, Project};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn create_makes_expected_tree_and_file_parses_back_equal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("demo");
    let project = Project::create(&root, "Demo").unwrap();
    for sub in ["scenes", "textures", "prefabs"] {
        assert!(root.join(sub).is_dir(), "{sub} missing");
    }
    assert!(root.join("scenes/main.scene").is_file());
    let scene = ymer_scene::Scene::load(root.join("scenes/main.scene")).unwrap();
    assert!(scene.entities.is_empty());
    assert_eq!(project.name, "Demo");
    assert_eq!(project.format, 1);
    assert_eq!(project.start_scene, "scenes/main.scene");
    assert_eq!(project.scenes_dir, "scenes");
    assert_eq!(project.textures_dir, "textures");
    assert_eq!(project.prefabs_dir, "prefabs");
    assert_eq!(
        project.game,
        Some(Game {
            module: "build/game.wasm".into()
        })
    );
    let text = fs::read_to_string(root.join(PROJECT_FILE)).unwrap();
    assert!(text.contains("Project("), "{text}");
    assert_eq!(Project::open(&root).unwrap(), project);
}

#[test]
fn create_refuses_non_empty_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "x").unwrap();
    let err = Project::create(dir.path(), "X").unwrap_err().to_string();
    assert!(err.contains("not empty"), "{err}");
}

#[test]
fn create_rejects_empty_name() {
    let dir = tempfile::tempdir().unwrap();
    let err = Project::create(&dir.path().join("p"), "  ")
        .unwrap_err()
        .to_string();
    assert!(err.contains("name"), "{err}");
}

#[test]
fn init_keeps_existing_files_and_names_from_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my_game");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("keep.txt"), "hello").unwrap();
    let project = Project::init(&root).unwrap();
    assert_eq!(project.name, "my_game");
    assert_eq!(fs::read_to_string(root.join("keep.txt")).unwrap(), "hello");
    assert!(root.join(PROJECT_FILE).is_file());
    assert_eq!(Project::open(&root).unwrap(), project);
}

#[test]
fn init_never_overwrites_existing_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    Project::create(&root, "Original").unwrap();
    let before = fs::read_to_string(root.join(PROJECT_FILE)).unwrap();
    let err = Project::init(&root).unwrap_err().to_string();
    assert!(err.contains("already"), "{err}");
    assert_eq!(fs::read_to_string(root.join(PROJECT_FILE)).unwrap(), before);
}

#[test]
fn open_missing_file_suggests_init() {
    let dir = tempfile::tempdir().unwrap();
    let err = Project::open(dir.path()).unwrap_err().to_string();
    assert!(err.contains("project.ymer"), "{err}");
    assert!(err.contains("ymer init"), "{err}");
}

#[test]
fn open_rejects_future_format() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    Project::create(&root, "P").unwrap();
    let path = root.join(PROJECT_FILE);
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("format: 1", "format: 2");
    fs::write(&path, text).unwrap();
    let err = Project::open(&root).unwrap_err().to_string();
    assert!(err.contains("project.ymer"), "{err}");
    assert!(err.contains("format 2"), "{err}");
    assert!(err.contains("newer"), "{err}");
}

#[test]
fn open_rejects_absolute_or_backslash_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    Project::create(&root, "P").unwrap();
    let path = root.join(PROJECT_FILE);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replace("\"scenes/main.scene\"", "\"..\\\\x.scene\""),
    )
    .unwrap();
    let err = Project::open(&root).unwrap_err().to_string();
    assert!(err.contains("start_scene"), "{err}");
}

#[test]
fn save_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    let mut project = Project::create(&root, "P").unwrap();
    project.name = "Renamed".into();
    project.start_scene = "scenes/menu.scene".into();
    project.game = None;
    project.save().unwrap();
    let reopened = Project::open(&root).unwrap();
    assert_eq!(reopened, project);
    assert_eq!(reopened.name, "Renamed");
    assert_eq!(reopened.game, None);
}

#[test]
fn game_manifest_uses_file_name_of_module() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p"), "Demo").unwrap();
    let manifest = project.game_manifest();
    assert_eq!(manifest.format, 1);
    assert_eq!(manifest.name, "Demo");
    assert_eq!(manifest.module, "game.wasm");
    assert_eq!(manifest.start_scene, "scenes/main.scene");
}

#[test]
fn cli_new_creates_project_in_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let out = cli::run(&args(&["new", "foo"]), dir.path()).unwrap();
    assert!(out.contains("foo"), "{out}");
    assert!(dir.path().join("foo").join(PROJECT_FILE).is_file());
}

#[test]
fn cli_init_uses_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("here");
    fs::create_dir(&cwd).unwrap();
    cli::run(&args(&["init"]), &cwd).unwrap();
    assert_eq!(Project::open(&cwd).unwrap().name, "here");
}

#[test]
fn cli_help_unknown_and_missing_args() {
    let dir = tempfile::tempdir().unwrap();
    for flag in ["--help", "-h", "help"] {
        let out = cli::run(&args(&[flag]), dir.path()).unwrap();
        assert!(
            out.contains("ymer new <name>") && out.contains("ymer init"),
            "{out}"
        );
    }
    assert!(cli::run(&[], dir.path()).unwrap().contains("Usage"));
    let err = cli::run(&args(&["bogus"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown command 'bogus'"), "{err}");
    let err = cli::run(&args(&["new"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("missing project name"), "{err}");
    let err = cli::run(&args(&["new", "a", "b"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("unexpected argument"), "{err}");
    let err = cli::run(&args(&["init", "x"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("unexpected argument"), "{err}");
    let err = cli::run(&args(&["new", "a/b"]), dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("invalid project name"), "{err}");
}

#[test]
fn scaffold_module_writes_a_buildable_cargo_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my game");
    std::fs::create_dir_all(&root).unwrap();
    let written = ymer_editor::project::scaffold_module(&root, "my game").unwrap();
    assert!(!written.is_empty());
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"my-game\""), "{manifest}");
    assert!(manifest.contains("cdylib"));
    assert!(
        manifest.contains("[workspace]"),
        "must not join a parent workspace"
    );
    assert!(manifest.contains("ymer-core"));
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(lib.contains("declare_module!"));
    assert!(root.join(".gitignore").is_file());
}

#[test]
fn scaffold_module_never_overwrites_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "# mine").unwrap();
    let err = ymer_editor::project::scaffold_module(dir.path(), "x").unwrap_err();
    assert!(err.to_string().contains("Cargo.toml"), "{err}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "# mine"
    );
    let dir2 = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir2.path().join("src")).unwrap();
    std::fs::write(dir2.path().join("src/lib.rs"), "// mine").unwrap();
    ymer_editor::project::scaffold_module(dir2.path(), "x").unwrap();
    assert_eq!(
        std::fs::read_to_string(dir2.path().join("src/lib.rs")).unwrap(),
        "// mine"
    );
}

#[test]
fn new_project_has_a_game_module() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("fresh");
    ymer_editor::project::Project::create(&root, "fresh").unwrap();
    assert!(root.join("Cargo.toml").is_file());
    assert!(root.join("src/lib.rs").is_file());
}

// ---- Where the game module's crate lives (Askr: `module/build/<name>.wasm`).

fn project_with_module(module: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    let mut project = Project::create(&root, "P").unwrap();
    project.game = Some(Game {
        module: module.into(),
    });
    project.save().unwrap();
    let project = Project::open(&root).unwrap();
    (dir, project)
}

#[test]
fn a_new_project_builds_its_module_in_the_project_root() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p"), "P").unwrap();
    assert_eq!(project.module_crate_dir(), project.root());
    assert_eq!(
        project.module_file(),
        Some(project.root().join("build/game.wasm"))
    );
}

#[test]
fn a_module_under_a_build_directory_is_built_from_the_crate_beside_it() {
    let (_dir, project) = project_with_module("module/build/askr_module.wasm");
    assert_eq!(project.module_crate_dir(), project.root().join("module"));
    assert_eq!(
        project.module_file(),
        Some(project.root().join("module/build/askr_module.wasm"))
    );
}

#[test]
fn a_module_outside_a_build_directory_is_built_in_the_project_root() {
    for module in ["game.wasm", "out/game.wasm", "module/out/game.wasm"] {
        let (_dir, project) = project_with_module(module);
        assert_eq!(project.module_crate_dir(), project.root(), "{module}");
    }
}

#[test]
fn a_project_without_a_game_builds_nothing_and_uses_the_root() {
    let (_dir, mut project) = project_with_module("build/game.wasm");
    project.game = None;
    assert_eq!(project.module_crate_dir(), project.root());
    assert_eq!(project.module_file(), None);
}

#[test]
fn the_project_file_format_is_unchanged_by_the_crate_rule() {
    let (_dir, project) = project_with_module("module/build/askr_module.wasm");
    let text = fs::read_to_string(project.root().join(PROJECT_FILE)).unwrap();
    assert!(text.contains("format: 1"), "{text}");
    assert!(!text.contains("crate"), "{text}");
}

// ---- A `game.ron` in the project root is the manifest template.

#[test]
fn without_a_game_ron_the_export_manifest_is_the_plain_one() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p"), "Demo").unwrap();
    assert_eq!(project.export_manifest().unwrap(), project.game_manifest());
}

#[test]
fn a_game_ron_in_the_root_keeps_its_presentation_fields() {
    let (_dir, mut project) = project_with_module("module/build/askr_module.wasm");
    project.start_scene = "scenes/main.scene".into();
    fs::write(
        project.root().join("game.ron"),
        r#"GameManifest(
    format: 1,
    name: "Old name",
    module: "stale.wasm",
    start_scene: "scenes/stale.scene",
    window: (title: "Askr", width: 960, height: 540, resizable: true),
    texture_filter: Nearest,
    clear_color: (r: 0.01, g: 0.02, b: 0.03, a: 1.0),
)"#,
    )
    .unwrap();
    let manifest = project.export_manifest().unwrap();
    // project.ymer decides name, module and start scene ...
    assert_eq!(manifest.name, "P");
    assert_eq!(manifest.module, "askr_module.wasm");
    assert_eq!(manifest.start_scene, "scenes/main.scene");
    // ... the template everything else.
    assert_eq!(manifest.window.width, 960);
    assert_eq!(manifest.window.title, "Askr");
    assert_eq!(
        manifest.texture_filter,
        ymer_runtime::manifest::TextureFilter::Nearest
    );
    assert!((manifest.clear_color.g - 0.02).abs() < 1e-6);
}

#[test]
fn a_broken_game_ron_is_an_error_that_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(&dir.path().join("p"), "Demo").unwrap();
    fs::write(project.root().join("game.ron"), "GameManifest(").unwrap();
    let err = format!("{:#}", project.export_manifest().unwrap_err());
    assert!(err.contains("game.ron"), "{err}");
}
