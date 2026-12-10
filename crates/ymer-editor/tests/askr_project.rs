//! Opening a real game project laid out like Askr: the module crate in
//! `module/` (its own workspace) with `game.module = "module/build/askr_module.wasm"`,
//! a `game.ron` template in the root, a scene with marker components, array
//! fields and module components the editor cannot edit.
//!
//! The first tests use a copy of Askr's `project.ymer` and `scenes/run.scene`
//! (`tests/fixtures/askr/`) and need nothing else. The `#[ignore]`d ones open
//! the Askr checkout itself (`YMER_ASKR_DIR`, default `../askr` beside this
//! repository), build its module with cargo and play it; run them with
//! `cargo test -p ymer-editor --test askr_project -- --ignored`.
//! `YMER_EDITOR_SHOTS=<dir>` makes them write editor screenshots there.

use std::path::{Path, PathBuf};

use ymer_core::{EntityName, Transform};
use ymer_editor::gui::{EditorGui, EditorState, InspectorRow, PlayState, render_gui};
use ymer_editor::project::Project;
use ymer_script::Description;

const PROJECT: &str = include_str!("fixtures/askr/project.ymer");
const RUN_SCENE: &str = include_str!("fixtures/askr/run.scene");

/// A temporary project with Askr's `project.ymer` and `scenes/run.scene`.
fn askr_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("project.ymer"), PROJECT).unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    std::fs::write(dir.path().join("scenes/run.scene"), RUN_SCENE).unwrap();
    dir
}

/// Scene files compared as data, so formatting does not count.
fn scene_value(path: &Path) -> ron::Value {
    ron::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn field_rows(state: &mut EditorState, index: usize) -> Vec<InspectorRow> {
    state.select(index);
    state.scene_rows()
}

#[test]
fn askrs_project_file_opens_and_builds_from_its_module_directory() {
    let dir = askr_copy();
    let project = Project::open(dir.path()).unwrap();
    assert_eq!(project.module_crate_dir(), dir.path().join("module"));
    assert_eq!(
        project.module_file(),
        Some(dir.path().join("module/build/askr_module.wasm"))
    );
}

#[test]
fn askrs_run_scene_opens_shows_every_entity_and_saves_unchanged() {
    let dir = askr_copy();
    let mut state = EditorState::open(Project::open(dir.path()).unwrap()).unwrap();
    assert_eq!(state.status(), "Ready");
    let names: Vec<String> = state.entities().iter().map(|e| e.label()).collect();
    assert_eq!(names, ["Camera2D", "Player", "Run"]);
    for index in 0..3 {
        assert!(!field_rows(&mut state, index).is_empty(), "entity {index}");
    }
    // The marker component (no fields) is listed like any other.
    let player = field_rows(&mut state, 1);
    assert!(
        player
            .iter()
            .any(|r| matches!(r, InspectorRow::Component { name, .. } if name == "Player")),
        "{player:?}"
    );
    let path = dir.path().join("scenes/run.scene");
    let before = scene_value(&path);
    state.save().unwrap();
    assert_eq!(scene_value(&path), before);
}

/// A module like Askr's, plus `Target { who: entity }` for the entity field.
const ASKR_LIKE: &str = r#"{
  "components": [
    {"name":"Player","fields":[],"default":{}},
    {"name":"PlayerInput","fields":[{"name":"dir","type":"i32x2"}],"default":{"dir":[0,0]}},
    {"name":"Health","fields":[{"name":"current","type":"i32"},{"name":"max","type":"i32"}],"default":{"current":5,"max":5}},
    {"name":"Target","fields":[{"name":"who","type":"entity"}],"default":{"who":null}}
  ],
  "systems": [
    {"id":0,"name":"player_input","reads":["Player"],"writes":["PlayerInput"]},
    {"id":1,"name":"chase","queries":[
      {"name":"player","with":["Player"],"reads":["Transform"]},
      {"name":"hunters","reads":["Target"],"writes":["Transform"]}
    ]}
  ]
}"#;

const ENTITY_FIELD_SCENE: &str = r#"Scene(entities: [
  SceneEntity(id: 1, components: {"Name": ("Player"),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))},
    dynamic: {"Player": {}, "Health": {"current": 5, "max": 5}}),
  SceneEntity(id: 7, parent: Some(1), components: {"Name": ("Hunter"),
    "Transform": (translation: (2.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))},
    dynamic: {"Target": {"who": 1}}),
])"#;

#[test]
fn entity_fields_are_shown_not_edited_and_survive_an_edit_and_save() {
    let dir = askr_copy();
    std::fs::write(dir.path().join("scenes/run.scene"), ENTITY_FIELD_SCENE).unwrap();
    let schema = Description::from_json(ASKR_LIKE.as_bytes()).unwrap();
    let mut state = EditorState::open(Project::open(dir.path()).unwrap())
        .unwrap()
        .with_module_schema(schema);
    let rows = field_rows(&mut state, 1);
    assert!(
        rows.iter()
            .any(|r| matches!(r, InspectorRow::Field { name, .. } if name == "who")),
        "{rows:?}"
    );
    assert!(state.set_field(1, "Target", "who", "3").is_err());
    // The multi-query system is matched without trouble.
    let _ = state.entity_systems(1);
    let _ = state.entity_systems(0);
    // Edit something else on the same entity, then save.
    state
        .set_field(1, "Transform", "translation.0", "4.0")
        .unwrap();
    state.save().unwrap();
    let saved = ymer_scene::Scene::load(dir.path().join("scenes/run.scene")).unwrap();
    let hunter = &saved.entities[1];
    assert_eq!(hunter.id, 7);
    assert_eq!(hunter.parent, Some(1));
    let target: ron::Value = ron::from_str(hunter.dynamic["Target"].get_ron()).unwrap();
    let expected: ron::Value = ron::from_str(r#"{"who": 1}"#).unwrap();
    assert_eq!(target, expected);
    assert!(hunter.components["Transform"].get_ron().contains("4.0"));
}

// ------------------------------------------------- the real Askr (ignored)

fn askr_dir() -> PathBuf {
    std::env::var_os("YMER_ASKR_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../askr"))
}

fn shots() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("YMER_EDITOR_SHOTS")?);
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

fn player_x(state: &EditorState) -> f32 {
    let world = state.runtime().expect("playing").world();
    world
        .iter_entities()
        .find(|e| e.get::<EntityName>().is_some_and(|n| n.0 == "Player"))
        .and_then(|e| e.get::<Transform>())
        .expect("the player")
        .translation
        .x
}

/// The user's path: open Askr, Build (cargo in `module/`, the wasm copied to
/// `module/build/askr_module.wasm`), Play, hold D.
#[test]
#[ignore = "needs the Askr checkout, cargo and the wasm32 target"]
fn askr_builds_plays_and_walks_right_in_the_editor() {
    let root = askr_dir();
    let project = Project::open(&root).unwrap();
    let installed = root.join("module/build/askr_module.wasm");
    let mut gui = EditorGui::new(EditorState::open(project).unwrap());
    assert_eq!(gui.code().root(), root.join("module"));
    let shots = shots();
    if let Some(dir) = &shots {
        let (back, image) = render_gui(gui, 1280, 720).unwrap();
        image.save(dir.join("01-askr-opened.png")).unwrap();
        gui = back;
    }

    gui.build();
    assert!(
        gui.state().status().starts_with("Build succeeded"),
        "{}",
        gui.state().status()
    );
    assert!(installed.is_file());
    let schema = gui.state().module_schema().expect("Askr's module loaded");
    assert!(schema.systems.iter().any(|s| s.queries.is_some()));
    // Every entity's inspector and system list, with the module loaded.
    for index in 0..gui.state().entities().len() {
        gui.state_mut().select(index);
        assert!(!gui.state().scene_rows().is_empty());
        let _ = gui.state().entity_systems(index);
    }
    gui.state_mut().select(1);
    gui.rebuild();
    if let Some(dir) = &shots {
        let (back, image) = render_gui(gui, 1280, 720).unwrap();
        image.save(dir.join("02-askr-built.png")).unwrap();
        gui = back;
    }

    let state = gui.state_mut();
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    for _ in 0..3 {
        state.step(1.0 / 60.0);
    }
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    let start = player_x(state);
    state.game_key("KeyD", true);
    for _ in 0..30 {
        state.step(1.0 / 60.0);
    }
    state.game_key("KeyD", false);
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    let moved = player_x(state);
    assert!(
        moved > start + 0.5,
        "the player walked from {start} to {moved}"
    );
    gui.rebuild();
    if let Some(dir) = &shots {
        let (back, image) = render_gui(gui, 1280, 720).unwrap();
        image.save(dir.join("03-askr-playing.png")).unwrap();
        gui = back;
    }
    gui.state_mut().stop();
}

/// Play shows what Askr's window shows: its clear colour, the world through its
/// camera and its own UI (the hp frame) on top. Plays a module that is already
/// built, `YMER_ASKR_WASM` or else Askr's `module/build/askr_module.wasm`, so
/// nothing in the Askr checkout is written.
#[test]
#[ignore = "needs the Askr checkout with its module built"]
fn askr_in_play_shows_its_ui_in_the_viewport() {
    let root = askr_dir();
    let project = Project::open(&root).unwrap();
    let wasm = std::env::var_os("YMER_ASKR_WASM")
        .map(PathBuf::from)
        .or_else(|| project.module_file())
        .expect("Askr has a game module");
    assert!(
        wasm.is_file(),
        "build Askr's module first: {}",
        wasm.display()
    );
    let state = EditorState::open(project)
        .unwrap()
        .with_module_override(&wasm);
    let mut gui = EditorGui::new(state);
    gui.state_mut().play();
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
    for _ in 0..10 {
        gui.state_mut().step(1.0 / 60.0);
    }
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
    let runtime = gui.state().runtime().unwrap();
    assert!(runtime.ui_document().is_some(), "Askr shows its UI");
    // The viewport alone, at the game's own size: the UI at scale 1.
    let view = gui.state_mut().render_viewport(960, 540).unwrap();
    gui.rebuild();
    let (back, image) = render_gui(gui, 1280, 720).unwrap();
    if let Some(dir) = shots() {
        image.save(dir.join("04-play-ui.png")).unwrap();
        view.save(dir.join("04-play-ui-viewport.png")).unwrap();
    }
    let mut gui = back;
    gui.state_mut().stop();
}
