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

/// Askr starts in its menu; the launch argument `run` goes straight to a run.
fn start_in_a_run(state: &mut EditorState, more: &[(&str, &str)]) {
    let mut args = ymer_runtime::launch::LaunchArgs::default();
    for (key, value) in [("run", "on")].iter().chain(more) {
        args.set(key, *value).unwrap();
    }
    state.runtime_mut().expect("playing").set_launch_args(args);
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
    start_in_a_run(state, &[]);
    for _ in 0..10 {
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

/// E-26: the live view on Askr, whose scenes have only a few entities; the
/// rooms, tiles and monsters are spawned by its module. Launch arguments put a
/// brute and a runner next to the player. Plays a built module as above and
/// writes `05-live.png` (paused, a monster selected, the live list filtered
/// by `Monster`) when `YMER_EDITOR_SHOTS` is set.
#[test]
#[ignore = "needs the Askr checkout with its module built"]
fn askr_paused_in_play_lists_the_running_world_and_inspects_a_monster() {
    use ymer_ui::{MonospaceMetrics, Vec2};
    let root = askr_dir();
    let project = Project::open(&root).unwrap();
    let wasm = std::env::var_os("YMER_ASKR_WASM")
        .map(PathBuf::from)
        .or_else(|| project.module_file())
        .expect("Askr has a game module");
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
    let args = [
        ("spawn", "brute@2.5,0.5;runner@-2.5,-1"),
        ("player-hp", "100"),
    ];
    start_in_a_run(gui.state_mut(), &args);
    for _ in 0..20 {
        gui.state_mut().step(1.0 / 60.0);
    }
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
    let all = gui.state().live_list();
    assert!(
        all.total > gui.state().entities().len() + 10,
        "the module spawned the world: {} running, {} in the scene",
        all.total,
        gui.state().entities().len()
    );

    gui.state_mut().pause();
    gui.rebuild();
    let m = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    let click = |gui: &mut EditorGui, id: &str| {
        let r = gui
            .rect_of(id, size, &m)
            .unwrap_or_else(|| panic!("no {id}"));
        gui.click_at(
            Vec2::new(r.x + r.width * 0.5, r.y + r.height * 0.5),
            size,
            &m,
        );
    };
    click(&mut gui, "live_component");
    gui.type_text("Monster", size, &m);
    let monsters = gui.state().live_list();
    assert!(monsters.matched >= 2, "{monsters:?}");
    // The brute next to the player, clicked in the paused view (found by scanning
    // the view with the same picking a click uses).
    let world = gui.state().runtime().unwrap().world();
    let brute = monsters
        .rows
        .iter()
        .map(|r| r.entity)
        .min_by(|a, b| {
            let d = |e: &bevy_ecs::entity::Entity| {
                let t = world.get::<Transform>(*e).unwrap().translation;
                (t.x - 2.5).powi(2) + (t.y - 0.5).powi(2)
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    let view = gui.rect_of("viewport_view", size, &m).unwrap();
    let (w, h) = (view.width.round() as u32, view.height.round() as u32);
    let mut at = None;
    'scan: for y in (0..h).step_by(8) {
        for x in (0..w).step_by(8) {
            if gui.state_mut().pick_live_at(x as f32, y as f32, w, h) == Some(brute) {
                at = Some(Vec2::new(view.x + x as f32, view.y + y as f32));
                break 'scan;
            }
        }
    }
    let at = at.expect("the brute is in view");
    gui.click_at(at, size, &m);
    assert_eq!(gui.state().live_selected(), Some(brute));
    let steps = gui.state().steps();
    // Paused: the window's ticks do not step the game.
    gui.state_mut().step(1.0 / 60.0);
    assert_eq!(gui.state().steps(), steps);
    let rows = gui.state().inspector_rows();
    for component in ["Transform", "Sprite", "Monster", "Health"] {
        assert!(
            rows.iter()
                .any(|r| matches!(r, InspectorRow::Component { name, .. } if name == component)),
            "{component}: {rows:?}"
        );
    }
    gui.rebuild();
    let (back, image) = render_gui(gui, 1280, 720).unwrap();
    if let Some(dir) = shots() {
        image.save(dir.join("05-live.png")).unwrap();
    }
    let mut gui = back;
    gui.state_mut().stop();
}

/// What a user does in Play: click "Spela" in Askr's menu, then the solo button.
#[test]
#[ignore = "needs the Askr checkout with its module built"]
fn a_run_is_started_by_clicking_through_askrs_menu() {
    let project = Project::open(&askr_dir()).unwrap();
    let wasm = project.module_file().expect("Askr has a game module");
    let mut state = EditorState::open(project)
        .unwrap()
        .with_module_override(&wasm);
    state.play();
    let (w, h) = (960, 540);
    state.set_play_view(w, h);
    for _ in 0..3 {
        state.step(1.0 / 60.0);
    }
    for id in ["menu:play", "play:solo"] {
        let runtime = state.runtime().expect("playing");
        let window = &runtime.manifest().window;
        let scale = (w as f32 / window.width as f32).min(h as f32 / window.height as f32);
        let document = runtime.ui_document().expect("the menu");
        let points = ymer_ui::Rect::new(0.0, 0.0, w as f32 / scale, h as f32 / scale);
        let laid_out = ymer_ui::layout(&document, points, &ymer_ui::MonospaceMetrics::default());
        let at = laid_out
            .rect(id)
            .unwrap_or_else(|| panic!("no {id}"))
            .center()
            * scale;
        state.game_pointer(Some(ymer_core::Vec2::new(at.x, at.y)));
        for pressed in [true, false] {
            state.game_button(pressed);
            state.step(1.0 / 60.0);
        }
        for _ in 0..3 {
            state.step(1.0 / 60.0);
        }
    }
    for _ in 0..20 {
        state.step(1.0 / 60.0);
    }
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    assert!(state.live_list().total > 100, "{}", state.live_list().total);
}
