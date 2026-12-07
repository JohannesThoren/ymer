//! The review fix pass: unsaved source and scene in Play/Reload/Export, cargo
//! artifact discovery, and small validation gaps.

mod common;

use std::path::{Path, PathBuf};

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
    let rect = gui.rect_of(id, SCREEN, &metrics()).unwrap_or_else(|| panic!("no node {id}"));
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
        EditorState::open(Project::open(&self.root()).unwrap()).unwrap().with_module_override(&self.module)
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
    assert_eq!(gui.state().play_state(), PlayState::Playing, "{}", gui.state().status());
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
    assert!(gui.state().status().starts_with("Exported"), "{}", gui.state().status());
}

#[test]
fn f5_a_failed_save_stops_play_and_is_reported() {
    let fx = Fixture::new();
    let mut gui = dirty_gui(fx.state());
    std::fs::remove_dir_all(fx.root().join("src")).unwrap();
    clicked(&mut gui, "play");
    assert_eq!(gui.state().play_state(), PlayState::Stopped);
    assert!(gui.state().status().contains("cannot write"), "{}", gui.state().status());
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
    assert!(gui.state().status().starts_with("Exported"), "{}", gui.state().status());
    let pak = PakArchive::open(&fx.root().join("export/game.pak")).unwrap();
    let text = String::from_utf8(pak.read("scenes/main.scene").unwrap()).unwrap();
    let scene = Scene::from_ron(&text).unwrap();
    assert_eq!(scene.entities.len(), 1, "the unsaved entity must be in the pak");
    // The file on disk is still the saved scene.
    assert_eq!(Scene::load(fx.root().join("scenes/main.scene")).unwrap().entities.len(), 0);
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
