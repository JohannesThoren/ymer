//! Play mode and the viewport: state transitions, a live runtime that is kept
//! apart from the edited scene, errors in the status bar and real pixels.
//! The game module is a hand-written WAT module, so no cargo build runs here.

mod common;

use std::path::{Path, PathBuf};

use ymer_editor::gui::{EditorGui, EditorState, PlayState, render_image};
use ymer_editor::project::Project;
use ymer_scene::{DynamicComponent, DynamicValue};
use ymer_ui::{MonospaceMetrics, Vec2};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// One component `Counter { v: f32 }` and one system that adds `dt` to every `v`.
fn counter_module() -> String {
    let json = r#"{"components":[{"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}}],"systems":[{"id":0,"name":"inc","reads":["Counter"],"writes":["Counter"]}]}"#;
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (local $out i32) (local $i i32) (local $n i32) (local $a i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 64))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
}

const SCENE: &str = r#"Scene(entities: [
  SceneEntity(id: 1, components: {
    "Name": ("Block"),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Sprite": (size: (4.0, 3.0), color: (r: 1.0, g: 0.0, b: 0.0, a: 1.0)),
  }, dynamic: {"Counter": {"v": 0.0}}),
])"#;

struct Fixture {
    dir: tempfile::TempDir,
    module: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Project::create(&dir.path().join("game"), "toy").unwrap();
        let scene = dir.path().join("game/scenes/main.scene");
        std::fs::write(&scene, SCENE).unwrap();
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
}

fn counter(state: &EditorState) -> f32 {
    let runtime = state.runtime().expect("a runtime while playing");
    let world = runtime.world();
    let mut found = None;
    for entity in world.iter_entities() {
        let counter = entity
            .get::<DynamicComponent>()
            .and_then(|d| d.get("Counter"))
            .and_then(|c| c.get("v"));
        if let Some(DynamicValue::F32(v)) = counter {
            found = Some(*v);
        }
    }
    found.expect("an entity with Counter")
}

fn edited_counter_text(state: &mut EditorState) -> String {
    state.select(0);
    let rows = state.scene_rows();
    let at = rows
        .iter()
        .position(
            |r| matches!(r, ymer_editor::gui::InspectorRow::Field { name, .. } if name == "v"),
        )
        .unwrap();
    match &rows[at] {
        ymer_editor::gui::InspectorRow::Field { value, .. } => value.clone(),
        _ => unreachable!(),
    }
}

#[test]
fn play_and_stop_move_between_states() {
    let fx = Fixture::new();
    let mut state = fx.state();
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(state.runtime().is_none());

    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    assert!(state.runtime().is_some());

    state.stop();
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(state.runtime().is_none());

    state.toggle_play();
    assert_eq!(state.play_state(), PlayState::Playing);
    state.toggle_play();
    assert_eq!(state.play_state(), PlayState::Stopped);
}

#[test]
fn stepping_changes_the_playing_world_but_not_the_edited_scene() {
    let fx = Fixture::new();
    let mut state = fx.state();
    state.play();
    assert_eq!(counter(&state), 0.0);
    for _ in 0..60 {
        state.step(1.0 / 60.0);
    }
    assert!((counter(&state) - 1.0).abs() < 1e-3, "{}", counter(&state));
    assert_eq!(state.steps(), 60);
    assert_eq!(edited_counter_text(&mut state), "0.0");

    // Stopping discards the run; playing again starts from the scene.
    state.stop();
    assert_eq!(edited_counter_text(&mut state), "0.0");
    state.play();
    assert_eq!(counter(&state), 0.0);
    assert_eq!(state.steps(), 0);
}

#[test]
fn stepping_while_stopped_does_nothing() {
    let fx = Fixture::new();
    let mut state = fx.state();
    state.step(0.5);
    assert_eq!(state.steps(), 0);
    assert_eq!(state.play_state(), PlayState::Stopped);
}

#[test]
fn a_missing_module_file_is_reported_in_the_status_bar() {
    let fx = Fixture::new();
    let mut state = EditorState::open(Project::open(&fx.root()).unwrap())
        .unwrap()
        .with_module_override(Path::new("/nonexistent/game.wasm"));
    state.play();
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(
        state.status().contains("cannot read the game module"),
        "{}",
        state.status()
    );
}

#[test]
fn a_broken_module_is_reported_and_stays_stopped() {
    let fx = Fixture::new();
    let bad = fx.dir.path().join("bad.wasm");
    std::fs::write(&bad, b"this is not wasm").unwrap();
    let mut state = EditorState::open(Project::open(&fx.root()).unwrap())
        .unwrap()
        .with_module_override(&bad);
    state.play();
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(
        state.status().starts_with("Play failed"),
        "{}",
        state.status()
    );
}

#[test]
fn without_a_module_override_a_project_without_cargo_toml_fails_clearly() {
    let fx = Fixture::new();
    // `Project::create` scaffolds a module; take it away.
    std::fs::remove_file(fx.root().join("Cargo.toml")).unwrap();
    let mut state = EditorState::open(Project::open(&fx.root()).unwrap()).unwrap();
    state.play();
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(state.status().contains("Cargo.toml"), "{}", state.status());
}

#[test]
fn clicking_play_and_stop_toggles_with_a_real_runtime() {
    let fx = Fixture::new();
    let mut gui = EditorGui::new(fx.state());
    let metrics = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    let play = gui.rect_of("play", size, &metrics).unwrap();
    gui.click_at(play.center(), size, &metrics);
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
    let stop = gui.rect_of("play", size, &metrics).unwrap();
    gui.click_at(stop.center(), size, &metrics);
    assert_eq!(gui.state().play_state(), PlayState::Stopped);
}

#[test]
fn export_without_a_runner_says_what_is_missing() {
    let fx = Fixture::new();
    let mut gui = EditorGui::new(fx.state());
    let metrics = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    let button = gui.rect_of("export", size, &metrics).unwrap();
    gui.click_at(button.center(), size, &metrics);
    assert!(
        gui.state()
            .status()
            .contains("Export needs ymer-runner next to the editor"),
        "{}",
        gui.state().status()
    );
}

#[test]
fn export_with_a_runner_writes_the_game_next_to_the_project() {
    let fx = Fixture::new();
    let runner = fx.dir.path().join("ymer-runner");
    std::fs::write(&runner, b"fake runner").unwrap();
    let mut state = fx.state().with_runner(&runner);
    state.export();
    let out = fx.root().join("export");
    assert!(out.join("game.pak").is_file(), "{}", state.status());
    assert!(out.join("toy").is_file());
    assert!(state.status().starts_with("Exported"), "{}", state.status());
}

/// Pixels of the viewport region (below the mode tag) that are not the clear colour.
fn viewport_stats(state: EditorState) -> (usize, usize, (u32, u32)) {
    let (gui, image) = render_image(state, 1280, 720).unwrap();
    let metrics = ymer_ui::MonospaceMetrics::default();
    let rect = gui
        .rect_of("viewport_view", Vec2::new(1280.0, 720.0), &metrics)
        .expect("the viewport view node");
    let (x0, y0) = (rect.x.round() as u32, rect.y.round() as u32);
    let (w, h) = (rect.width.round() as u32, rect.height.round() as u32);
    let background = *image.get_pixel(x0 + 2, y0 + 2);
    let mut other = 0;
    let mut reddish = 0;
    // The first rows hold the mode tag.
    for y in y0 + 40..y0 + h {
        for x in x0..x0 + w {
            let p = image.get_pixel(x, y);
            if *p != background {
                other += 1;
            }
            if p[0] > 150 && p[1] < 60 && p[2] < 60 {
                reddish += 1;
            }
        }
    }
    (other, reddish, (w, h))
}

#[test]
fn the_viewport_draws_the_scene() {
    let fx = Fixture::new();
    let (other, reddish, (w, h)) = viewport_stats(fx.state());
    assert!(w > 400 && h > 300, "viewport {w}x{h}");
    assert!(other > 1000, "only {other} non-background pixels");
    assert!(reddish > 1000, "only {reddish} red pixels");
}

#[test]
fn the_viewport_draws_the_playing_world_too() {
    let fx = Fixture::new();
    let mut state = fx.state();
    state.play();
    state.step(1.0 / 60.0);
    let (_, reddish, _) = viewport_stats(state);
    assert!(reddish > 1000, "only {reddish} red pixels while playing");
}

#[test]
fn an_empty_scene_leaves_the_viewport_empty() {
    let fx = Fixture::new();
    std::fs::write(fx.root().join("scenes/main.scene"), "Scene(entities: [])").unwrap();
    let (other, _, _) = viewport_stats(fx.state());
    assert_eq!(other, 0);
}

// ---- Play runs the game the way `ymer-runner` does.

fn game_input(state: &EditorState) -> ymer_core::Input {
    state
        .runtime()
        .expect("a runtime while playing")
        .world()
        .resource::<ymer_core::Input>()
        .clone()
}

#[test]
fn keys_reach_the_playing_game_and_one_shot_presses_end_with_the_frame() {
    let fx = Fixture::new();
    let mut state = fx.state();
    // Stopped: nothing to send to, and nothing breaks.
    state.game_key("KeyD", true);
    state.play();
    state.game_key("KeyD", true);
    let input = game_input(&state);
    assert!(input.is_down("KeyD") && input.just_pressed("KeyD"));
    state.step(1.0 / 60.0);
    let input = game_input(&state);
    assert!(input.is_down("KeyD"), "held across frames");
    assert!(
        !input.just_pressed("KeyD"),
        "a press is reported for one frame"
    );
    state.game_key("KeyD", false);
    assert!(!game_input(&state).is_down("KeyD"));
    // A new run starts with no keys held.
    state.game_key("KeyW", true);
    state.stop();
    state.play();
    assert!(!game_input(&state).is_down("KeyW"));
}

#[test]
fn play_reads_the_presentation_fields_of_the_root_game_ron() {
    let fx = Fixture::new();
    std::fs::write(
        fx.root().join("game.ron"),
        "GameManifest(format: 1, name: \"x\", module: \"x.wasm\", start_scene: \"x\", texture_filter: Nearest)",
    )
    .unwrap();
    let mut state = fx.state();
    state.play();
    let manifest = state.runtime().expect("playing").manifest().clone();
    assert_eq!(
        manifest.texture_filter,
        ymer_runtime::manifest::TextureFilter::Nearest
    );
    assert_eq!(manifest.name, "toy");
}

#[test]
fn play_layers_the_projects_mods_over_the_game_like_the_runner() {
    let fx = Fixture::new();
    std::fs::write(fx.root().join("textures/hero.txt"), b"base").unwrap();
    let data = fx.root().join("mods/data");
    std::fs::create_dir_all(data.join("textures")).unwrap();
    std::fs::write(
        data.join("mod.json"),
        r#"{"id":"data","version":"1","api":1,"name":"Data"}"#,
    )
    .unwrap();
    std::fs::write(data.join("textures/hero.txt"), b"modded").unwrap();
    std::fs::write(data.join("textures/extra.txt"), b"new").unwrap();
    let mut state = fx.state();
    state.play();
    let runtime = state.runtime().expect("playing");
    let source = runtime.source();
    assert_eq!(source.read("textures/hero.txt").unwrap(), b"modded");
    assert_eq!(source.read("textures/extra.txt").unwrap(), b"new");
    assert!(
        runtime.mod_catalog().iter().any(|m| m.id == "data"),
        "the game sees the mod in its catalogue"
    );
}

#[test]
fn a_playing_world_with_a_camera_is_shown_through_that_camera() {
    // The scene's camera looks far to the right of the red block: through it the
    // view shows nothing red, while the editor's own view (stopped) does.
    let fx = Fixture::new();
    let scene = SCENE.replace(
        "])",
        r#"  SceneEntity(id: 2, components: {
    "Transform": (translation: (100.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Camera": (orthographic: true, ortho_height: 5.0, fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0),
  }),
])"#,
    );
    std::fs::write(fx.root().join("scenes/main.scene"), scene).unwrap();
    let (_, stopped_red, _) = viewport_stats(fx.state());
    assert!(stopped_red > 1000, "the editor view fits the block");
    let mut state = fx.state();
    state.play();
    state.step(1.0 / 60.0);
    let (_, playing_red, _) = viewport_stats(state);
    assert_eq!(playing_red, 0, "the game camera looks away from the block");
}

// ---- The game's own UI and clear colour in the viewport, and UI input.

/// A 960 x 540 game with a blue clear colour; the red block's scene without the
/// module component, and a module whose `ymer_ui` returns `tpl`.
fn ui_state(tpl: &str) -> (tempfile::TempDir, EditorState) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    Project::create(&root, "toy").unwrap();
    let scene = SCENE.replace(r#", dynamic: {"Counter": {"v": 0.0}}"#, "");
    std::fs::write(root.join("scenes/main.scene"), scene).unwrap();
    std::fs::write(
        root.join("game.ron"),
        r#"GameManifest(format: 1, name: "x", module: "x.wasm", start_scene: "x",
            window: (title: "toy", width: 960, height: 540, resizable: true),
            clear_color: (r: 0.0, g: 0.0, b: 1.0, a: 1.0))"#,
    )
    .unwrap();
    let module = dir.path().join("ui.wat");
    std::fs::write(&module, common::ui_module(tpl)).unwrap();
    let state = EditorState::open(Project::open(&root).unwrap())
        .unwrap()
        .with_module_override(&module);
    (dir, state)
}

/// A green 480 x 270 point panel in the top left corner, half the 960 x 540 game.
const GREEN_PANEL: &str = r##"{"nodes":[
  {"kind":"panel","id":"hud","anchor":"top_left","size":[480,270],"background":"#00ff00"},
  {"kind":"label","id":"n","text":"0","anchor":"bottom_right"}]}"##;

fn is_green(p: [u8; 4]) -> bool {
    p[1] > 200 && p[0] < 40 && p[2] < 40
}

#[test]
fn play_draws_the_clear_colour_the_world_and_the_game_ui_on_top_scaled_to_the_game_window() {
    let (_dir, mut state) = ui_state(GREEN_PANEL);
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    state.step(1.0 / 60.0);
    // Half the game window: the UI is drawn at scale 0.5, so the panel is 240 x 135 pixels.
    let image = state.render_viewport(480, 270).unwrap();
    let px = |x: u32, y: u32| image.get_pixel(x, y).0;
    assert_eq!(px(479, 269), [0, 0, 255, 255], "game.ron's clear colour");
    assert!(is_green(px(10, 10)), "{:?}", px(10, 10));
    assert!(is_green(px(230, 125)), "{:?}", px(230, 125));
    assert!(
        is_green(px(200, 100)),
        "the UI covers the block: {:?}",
        px(200, 100)
    );
    assert!(!is_green(px(250, 10)), "{:?}", px(250, 10));
    assert!(!is_green(px(10, 145)), "{:?}", px(10, 145));
    let red = px(300, 200);
    assert!(
        red[0] > 150 && red[1] < 60 && red[2] < 60,
        "the world: {red:?}"
    );
    // Stopped, the editor's own background again and no UI.
    state.stop();
    let image = state.render_viewport(480, 270).unwrap();
    assert_ne!(image.get_pixel(479, 269).0, [0, 0, 255, 255]);
    assert!(!is_green(image.get_pixel(10, 10).0));
}

/// A 100 x 40 point button in the top left corner and a label counting the clicks
/// the module was told about.
const BUTTON: &str = r#"{"nodes":[
  {"kind":"button","id":"go","text":"Go","anchor":"top_left","size":[100,40]},
  {"kind":"label","id":"n","text":"0","anchor":"bottom_left"}]}"#;

fn clicks_seen(gui: &EditorGui) -> String {
    let document = gui.state().runtime().unwrap().ui_document().expect("a UI");
    document.find("n").unwrap().kind.text().unwrap().to_string()
}

fn pointer_over_ui(gui: &EditorGui) -> bool {
    gui.state()
        .runtime()
        .unwrap()
        .world()
        .get_resource::<ymer_runtime::doc_host::DocumentFocus>()
        .is_some_and(|f| f.pointer_over)
}

#[test]
fn hover_and_a_click_on_a_game_ui_button_in_the_viewport_reach_the_game() {
    let (_dir, state) = ui_state(BUTTON);
    let mut gui = EditorGui::new(state);
    gui.state_mut().play();
    assert!(gui.state().runtime().is_some(), "{}", gui.state().status());
    gui.state_mut().step(1.0 / 60.0);
    let m = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    let view = gui.rect_of("viewport_view", size, &m).unwrap();
    // The game's 960 x 540 points fit the viewport.
    let s = (view.width / 960.0).min(view.height / 540.0);
    let on_button = Vec2::new(view.x + 50.0 * s, view.y + 20.0 * s);
    let step = |gui: &mut EditorGui| gui.state_mut().step(1.0 / 60.0);

    gui.game_pointer(on_button, size, &m);
    step(&mut gui);
    assert!(pointer_over_ui(&gui), "hovering the button");
    gui.game_button(true);
    step(&mut gui);
    gui.game_button(false);
    step(&mut gui);
    assert_eq!(clicks_seen(&gui), "1");

    // Over the world: not over the UI, and a click there is no UI click.
    let in_world = Vec2::new(view.x + view.width * 0.5, view.y + view.height * 0.5);
    gui.game_pointer(in_world, size, &m);
    step(&mut gui);
    assert!(!pointer_over_ui(&gui));
    // A press outside the viewport never reaches the game.
    gui.game_pointer(Vec2::new(2.0, 2.0), size, &m);
    gui.game_button(true);
    let input = game_input(gui.state());
    assert!(!input.mouse_is_down("Left"));
    gui.game_button(false);
    step(&mut gui);
    assert_eq!(clicks_seen(&gui), "1");
}
