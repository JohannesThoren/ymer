//! The review fix pass: unsaved source and scene in Play/Reload/Export, cargo
//! artifact discovery, and small validation gaps.

mod common;

use std::path::PathBuf;

use common::counter_module;
use ymer_core::AssetSource;
use ymer_editor::gui::{EditorGui, EditorState, Mode, PlayState};
use ymer_editor::project::Project;
use ymer_pak::PakArchive;
use ymer_scene::Scene;
use ymer_ui::{MonospaceMetrics, Vec2};

const SCREEN: Vec2 = Vec2::new(1280.0, 720.0);

fn metrics() -> MonospaceMetrics {
    MonospaceMetrics::default()
}

fn clicked(gui: &mut EditorGui, id: &str) {
    let rect = gui
        .rect_of(id, SCREEN, &metrics())
        .unwrap_or_else(|| panic!("no node {id}"));
    gui.click_at(rect.center(), SCREEN, &metrics());
}

/// A game project with a crate (`src/lib.rs`) and a prebuilt counter module
/// used as the module override, so nothing needs cargo.
struct Fixture {
    dir: tempfile::TempDir,
    module: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        Project::create(&root, "toy").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"toy\"\n").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "// original\n").unwrap();
        let module = dir.path().join("counter.wat");
        std::fs::write(&module, counter_module()).unwrap();
        Self { dir, module }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("game")
    }

    fn state(&self) -> EditorState {
        EditorState::open(Project::open(&self.root()).unwrap())
            .unwrap()
            .with_module_override(&self.module)
    }

    fn lib(&self) -> String {
        std::fs::read_to_string(self.root().join("src/lib.rs")).unwrap()
    }

    fn runner(&self) -> PathBuf {
        let runner = self.dir.path().join("ymer-runner");
        std::fs::write(&runner, b"fake runner").unwrap();
        runner
    }
}

/// A GUI with `src/lib.rs` open and an unsaved edit in it.
fn dirty_gui(state: EditorState) -> EditorGui {
    let mut gui = EditorGui::new(state);
    gui.set_mode(Mode::Code);
    gui.code_mut().open_file("src/lib.rs").unwrap();
    gui.rebuild();
    gui.type_text("// edited ", SCREEN, &metrics());
    assert!(gui.code().active().unwrap().is_dirty());
    gui.set_mode(Mode::Scene);
    gui
}

// ------------------------------------------------------------------ F5

#[test]
fn f5_play_saves_unsaved_source_first() {
    let fx = Fixture::new();
    let mut gui = dirty_gui(fx.state());
    clicked(&mut gui, "play");
    assert!(fx.lib().starts_with("// edited "), "{}", fx.lib());
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
}

#[test]
fn f5_reload_code_saves_unsaved_source_first() {
    let fx = Fixture::new();
    let mut gui = dirty_gui(fx.state());
    clicked(&mut gui, "reload_code");
    assert!(fx.lib().starts_with("// edited "), "{}", fx.lib());
}

#[test]
fn f5_export_saves_unsaved_source_first() {
    let fx = Fixture::new();
    let mut gui = dirty_gui(fx.state().with_runner(fx.runner()));
    clicked(&mut gui, "export");
    assert!(fx.lib().starts_with("// edited "), "{}", fx.lib());
    assert!(
        gui.state().status().starts_with("Exported"),
        "{}",
        gui.state().status()
    );
}

#[test]
fn f5_a_failed_save_stops_play_and_is_reported() {
    let fx = Fixture::new();
    let mut gui = dirty_gui(fx.state());
    std::fs::remove_dir_all(fx.root().join("src")).unwrap();
    clicked(&mut gui, "play");
    assert_eq!(gui.state().play_state(), PlayState::Stopped);
    assert!(
        gui.state().status().contains("cannot write"),
        "{}",
        gui.state().status()
    );
}

// ------------------------------------------------------------------ F6

#[test]
fn f6_export_ships_the_edited_scene_not_the_saved_one() {
    let fx = Fixture::new();
    let mut state = fx.state().with_runner(fx.runner());
    state.add_entity().unwrap();
    assert!(state.is_dirty());
    let mut gui = EditorGui::new(state);
    clicked(&mut gui, "export");
    assert!(
        gui.state().status().starts_with("Exported"),
        "{}",
        gui.state().status()
    );
    let pak = PakArchive::open(fx.root().join("export/game.pak")).unwrap();
    let text = String::from_utf8(pak.read("scenes/main.scene").unwrap()).unwrap();
    let scene = Scene::from_ron(&text).unwrap();
    assert_eq!(
        scene.entities.len(),
        1,
        "the unsaved entity must be in the pak"
    );
    // The file on disk is still the saved scene.
    assert_eq!(
        Scene::load(fx.root().join("scenes/main.scene"))
            .unwrap()
            .entities
            .len(),
        0
    );
}

// ------------------------------------------------------------------ F7

mod f7 {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::process::Output;

    use ymer_editor::export::{build_module_with, find_module, parse_wasm_artifact};
    use ymer_editor::project::Project;

    fn artifact(manifest: &str, kind: &str, files: &[&str]) -> String {
        let files: Vec<String> = files.iter().map(|f| format!("{f:?}")).collect();
        format!(
            r#"{{"reason":"compiler-artifact","package_id":"p 0.1.0 (path+file:///x)","manifest_path":{manifest:?},"target":{{"kind":["{kind}"],"crate_types":["{kind}"],"name":"toy"}},"profile":{{"opt_level":"3"}},"features":[],"filenames":[{}],"executable":null,"fresh":false}}"#,
            files.join(",")
        )
    }

    #[test]
    fn the_wasm_of_the_module_crate_is_taken_from_the_artifact_lines() {
        let out = [
            r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused","spans":[]}}"#.to_string(),
            "not json at all".to_string(),
            artifact("/reg/dep/Cargo.toml", "lib", &["/t/wasm32-unknown-unknown/release/deps/libdep.rlib"]),
            artifact("/p/toy/Cargo.toml", "cdylib", &["/t/wasm32-unknown-unknown/release/deps/toy.wasm", "/t/wasm32-unknown-unknown/release/toy.wasm"]),
            r#"{"reason":"build-finished","success":true}"#.to_string(),
        ]
        .join("\n");
        let found = parse_wasm_artifact(&out, Path::new("/p/toy/Cargo.toml")).unwrap();
        assert_eq!(
            found,
            PathBuf::from("/t/wasm32-unknown-unknown/release/toy.wasm")
        );
    }

    #[test]
    fn a_path_with_spaces_survives() {
        let out = artifact(
            "/my proj/Cargo.toml",
            "cdylib",
            &["/my target dir/wasm32-unknown-unknown/release/toy game.wasm"],
        );
        assert_eq!(
            parse_wasm_artifact(&out, Path::new("/my proj/Cargo.toml")),
            Some(PathBuf::from(
                "/my target dir/wasm32-unknown-unknown/release/toy game.wasm"
            ))
        );
    }

    #[test]
    fn no_artifact_lines_means_no_module() {
        let out = "{\"reason\":\"build-finished\",\"success\":true}\nwarning: plain text\n";
        assert_eq!(parse_wasm_artifact(out, Path::new("/p/Cargo.toml")), None);
        let rlib = artifact("/p/Cargo.toml", "lib", &["/t/libtoy.rlib"]);
        assert_eq!(parse_wasm_artifact(&rlib, Path::new("/p/Cargo.toml")), None);
    }

    #[test]
    fn the_module_crate_wins_over_other_wasm_artifacts() {
        let out = [
            artifact("/ws/other/Cargo.toml", "cdylib", &["/t/other.wasm"]),
            artifact("/ws/toy/Cargo.toml", "cdylib", &["/t/toy.wasm"]),
        ]
        .join("\n");
        assert_eq!(
            parse_wasm_artifact(&out, Path::new("/ws/toy/Cargo.toml")),
            Some(PathBuf::from("/t/toy.wasm"))
        );
    }

    #[test]
    fn a_virtual_workspace_root_accepts_the_single_cdylib() {
        let one = artifact("/ws/toy/Cargo.toml", "cdylib", &["/t/toy.wasm"]);
        assert_eq!(
            parse_wasm_artifact(&one, Path::new("/ws/Cargo.toml")),
            Some(PathBuf::from("/t/toy.wasm"))
        );
        let two = [one, artifact("/ws/b/Cargo.toml", "cdylib", &["/t/b.wasm"])].join("\n");
        assert_eq!(parse_wasm_artifact(&two, Path::new("/ws/Cargo.toml")), None);
    }

    fn project(dir: &Path) -> Project {
        let root = dir.join("game");
        let project = Project::create(&root, "toy").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"toy\"\n").unwrap();
        project
    }

    fn ok_output(stdout: String) -> Output {
        #[cfg(unix)]
        let status = std::os::unix::process::ExitStatusExt::from_raw(0);
        #[cfg(windows)]
        let status = std::os::windows::process::ExitStatusExt::from_raw(0);
        Output {
            status,
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
        }
    }

    #[test]
    fn a_custom_target_dir_is_honoured_and_find_module_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let project = project(dir.path());
        // Like CARGO_TARGET_DIR: the module is nowhere under <root>/target.
        let custom = dir.path().join("elsewhere/wasm32-unknown-unknown/release");
        std::fs::create_dir_all(&custom).unwrap();
        let wasm = custom.join("toy.wasm");
        std::fs::write(&wasm, b"\0asm").unwrap();
        let manifest = project.root().join("Cargo.toml");
        let line = artifact(
            manifest.to_str().unwrap(),
            "cdylib",
            &[wasm.to_str().unwrap()],
        );
        let seen = RefCell::new(Vec::new());
        let run = |root: &Path| {
            seen.borrow_mut().push(root.to_path_buf());
            Ok(ok_output(line.clone()))
        };
        assert!(find_module(project.root()).is_err());
        // The build is copied to `game.module`, which is what comes back.
        let installed = build_module_with(&project, &run).unwrap();
        assert_eq!(Some(installed.clone()), project.module_file());
        assert_eq!(std::fs::read(installed).unwrap(), b"\0asm");
        assert_eq!(seen.borrow().len(), 1, "cargo runs once");
    }

    #[test]
    fn stale_wasm_files_do_not_confuse_the_build() {
        let dir = tempfile::tempdir().unwrap();
        let project = project(dir.path());
        let release = project.root().join("target/wasm32-unknown-unknown/release");
        std::fs::create_dir_all(&release).unwrap();
        std::fs::write(release.join("old_name.wasm"), b"\0asm old").unwrap();
        std::fs::write(release.join("toy.wasm"), b"\0asm toy").unwrap();
        let manifest = project.root().join("Cargo.toml");
        let line = artifact(
            manifest.to_str().unwrap(),
            "cdylib",
            &[release.join("toy.wasm").to_str().unwrap()],
        );
        let run = |_: &Path| Ok(ok_output(line.clone()));
        let installed = build_module_with(&project, &run).unwrap();
        assert_eq!(std::fs::read(installed).unwrap(), b"\0asm toy");
    }

    #[test]
    fn without_cargo_an_already_built_module_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let project = project(dir.path());
        let release = project.root().join("target/wasm32-unknown-unknown/release");
        std::fs::create_dir_all(&release).unwrap();
        std::fs::write(release.join("toy.wasm"), b"\0asm").unwrap();
        let run = |_: &Path| {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no cargo",
            ))
        };
        assert_eq!(
            build_module_with(&project, &run).unwrap(),
            project.module_file().unwrap(),
            "the found module is copied to game.module"
        );
        std::fs::remove_dir_all(project.root().join("target")).unwrap();
        let err = build_module_with(&project, &run).unwrap_err();
        assert!(format!("{err:#}").contains("cannot run cargo"), "{err:#}");
    }
}

mod f7_build {
    use super::*;
    use ymer_editor::gui::{BuildOutcome, BuildRunner};

    /// A runner that "builds" to a known module file and counts its builds.
    struct Artifact {
        wasm: PathBuf,
        builds: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl BuildRunner for Artifact {
        fn build(&mut self, _project: &Project) -> BuildOutcome {
            self.builds
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            BuildOutcome {
                success: true,
                diagnostics: vec![],
            }
        }

        fn artifact(&self) -> Option<PathBuf> {
            Some(self.wasm.clone())
        }
    }

    #[test]
    fn build_loads_the_artifact_the_runner_reports_without_building_again() {
        let fx = Fixture::new();
        // No module override: the schema must come from the reported artifact.
        let state = EditorState::open(Project::open(&fx.root()).unwrap()).unwrap();
        let builds = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut gui = EditorGui::new(state).with_runner(Artifact {
            wasm: fx.module.clone(),
            builds: builds.clone(),
        });
        gui.build();
        let schema = gui
            .state()
            .module_schema()
            .unwrap_or_else(|| panic!("{}", gui.state().status()));
        assert!(schema.component_index("Counter").is_some());
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(
            gui.state().status().starts_with("Build succeeded"),
            "{}",
            gui.state().status()
        );
    }
}

// ------------------------------------------------------------------ F11

mod f11 {
    use ymer_editor::gui::{describe_system, systems_for_entity, systems_needing_one};
    use ymer_script::Description;

    fn schema() -> Description {
        Description::from_json(
            br#"{"components":[{"name":"Tag","fields":[],"default":{}}],"systems":[{"id":0,"name":"tick"}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_system_without_components_skips_entities_without_module_components() {
        let schema = schema();
        assert!(systems_for_entity(&schema, &[]).is_empty());
        assert!(systems_for_entity(&schema, &["Transform", "Sprite", "Name"]).is_empty());
    }

    #[test]
    fn a_system_without_components_runs_once_the_entity_has_a_module_component() {
        let schema = schema();
        let found = systems_for_entity(&schema, &["Transform", "Tag"]);
        assert_eq!(found.len(), 1);
        assert_eq!(describe_system(&found[0]), "tick - no components");
    }

    #[test]
    fn adding_a_module_component_is_what_such_a_system_needs() {
        let schema = schema();
        let near = systems_needing_one(&schema, &["Transform"]);
        assert_eq!(near.len(), 1);
        assert_eq!(near[0].missing, ["a module component"]);
    }
}

// ------------------------------------------------------------------ F12

mod f12 {
    use std::path::Path;
    use ymer_editor::export::{ExportOptions, export_game, export_pak};
    use ymer_editor::project::Project;

    fn edit(root: &Path, from: &str, to: &str) {
        let file = root.join("project.ymer");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(from), "{text}");
        std::fs::write(&file, text.replace(from, to)).unwrap();
    }

    #[test]
    fn a_dot_directory_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        Project::create(&dir.path().join("p"), "p").unwrap();
        for bad in [".", "./", "scenes/.."] {
            let root = dir.path().join("p");
            let text = std::fs::read_to_string(root.join("project.ymer")).unwrap();
            edit(
                &root,
                "textures_dir: \"textures\"",
                &format!("textures_dir: {bad:?}"),
            );
            let err = Project::open(&root).unwrap_err();
            assert!(
                format!("{err:#}").contains("textures_dir"),
                "{bad}: {err:#}"
            );
            std::fs::write(root.join("project.ymer"), text).unwrap();
        }
    }

    #[test]
    fn names_that_collide_with_the_pak_or_leave_the_directory_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        for (i, bad) in ["game.pak", "Game.Pak", ".", "..", " .. "]
            .into_iter()
            .enumerate()
        {
            let err = Project::create(&dir.path().join(format!("p{i}")), bad).unwrap_err();
            assert!(format!("{err:#}").contains("name"), "{bad}: {err:#}");
        }
        // A name that sanitizes to a collision is caught as well.
        assert!(Project::create(&dir.path().join("q"), "game.pak").is_err());
        assert!(Project::create(&dir.path().join("ok"), "game.pak2").is_ok());
    }

    #[test]
    fn export_refuses_a_start_scene_outside_the_exported_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        Project::create(&root, "p").unwrap();
        std::fs::create_dir_all(root.join("levels")).unwrap();
        std::fs::write(root.join("levels/one.scene"), "Scene(entities: [])").unwrap();
        edit(&root, "scenes/main.scene", "levels/one.scene");
        let project = Project::open(&root).unwrap();
        let wasm = dir.path().join("m.wasm");
        std::fs::write(&wasm, b"\0asm\x01\0\0\0").unwrap();
        let err = export_pak(&project, &wasm, &dir.path().join("game.pak")).unwrap_err();
        assert!(format!("{err:#}").contains("start_scene"), "{err:#}");
        let runner = dir.path().join("runner");
        std::fs::write(&runner, b"r").unwrap();
        let opts = ExportOptions { module: Some(wasm) };
        let err = export_game(&project, &runner, &dir.path().join("out"), &opts).unwrap_err();
        assert!(format!("{err:#}").contains("start_scene"), "{err:#}");
    }
}

// ------------------------------------------------------------------ F17

#[test]
fn f17_delete_in_code_mode_keeps_the_selected_entity() {
    use ymer_ui::Key;
    let fx = Fixture::new();
    let mut state = fx.state();
    let index = state.add_entity().unwrap();
    state.select(index);
    let mut gui = EditorGui::new(state);
    gui.set_mode(Mode::Code); // no file open, no focused field
    gui.press_key(Key::Delete, SCREEN, &metrics());
    assert_eq!(gui.state().entities().len(), 1);
    gui.set_mode(Mode::Scene);
    gui.press_key(Key::Delete, SCREEN, &metrics());
    assert_eq!(
        gui.state().entities().len(),
        0,
        "Delete still works in Scene mode"
    );
}

// ------------------------------------------------------------------ F19

#[cfg(unix)]
#[test]
fn f19_a_symlink_loop_in_src_is_not_followed() {
    use ymer_editor::gui::CodeEditor;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("lib.rs"), "").unwrap();
    std::fs::write(src.join("sub/inner.rs"), "").unwrap();
    std::os::unix::fs::symlink(&src, src.join("sub/loop")).unwrap();
    std::os::unix::fs::symlink(src.join("lib.rs"), src.join("linked.rs")).unwrap();
    let editor = CodeEditor::open(dir.path());
    assert_eq!(editor.files(), ["src/lib.rs", "src/sub/inner.rs"]);
}

// ------------------------------------------------------------------ F16

fn module_with(fx: &Fixture, from: &str, to: &str, file: &str) -> EditorState {
    assert_eq!(from.len(), to.len());
    let wat = counter_module().replace(&common::esc(from.as_bytes()), &common::esc(to.as_bytes()));
    let path = fx.dir.path().join(file);
    std::fs::write(&path, wat).unwrap();
    EditorState::open(Project::open(&fx.root()).unwrap())
        .unwrap()
        .with_module_override(path)
}

#[test]
fn f16_a_component_name_with_a_dot_is_rejected_when_loading_the_module() {
    let fx = Fixture::new();
    let mut state = module_with(&fx, "Counter", "Coun.er", "dot.wat");
    state.reload_module();
    assert!(state.module_schema().is_none());
    let error = state.module_error().expect("an error");
    assert!(
        error.contains("Coun.er") && error.contains("A-Z"),
        "{error}"
    );
    assert!(state.status().starts_with("Code: "), "{}", state.status());
}

#[test]
fn f16_a_field_name_outside_the_allowed_characters_is_rejected() {
    let fx = Fixture::new();
    // The field is `"v"` in the module's JSON; `"."` keeps the length.
    let mut state = module_with(&fx, "\"v\"", "\".\"", "field.wat");
    state.reload_module();
    assert!(state.module_schema().is_none());
    let error = state.module_error().expect("an error");
    assert!(
        error.contains("Counter") && error.contains("field"),
        "{error}"
    );
}

#[test]
fn f16_valid_names_still_load() {
    let fx = Fixture::new();
    let mut state = fx.state();
    state.reload_module();
    assert!(state.module_schema().is_some(), "{}", state.status());
}
