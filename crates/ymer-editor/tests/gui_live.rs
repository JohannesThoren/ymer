//! E-26: the live view while playing. The hierarchy lists the running world
//! (what the module spawned, not the scene), a click in the viewport picks a
//! sprite through the game's camera, the inspector shows the selected entity's
//! current values, and the game can be paused and stepped one frame.
//! The module is a hand-written WAT module; "spawned" entities are put into the
//! runtime's world directly, as a module's spawn commands would.

mod common;

use bevy_ecs::prelude::Entity;
use ymer_core::{Color, EntityName, Sprite, Transform, Vec2, Vec3};
use ymer_editor::gui::{EditorGui, EditorState, InspectorRow, LIVE_PAGE, PlayState};
use ymer_editor::project::Project;
use ymer_scene::{DynamicComponent, DynamicValue};
use ymer_ui::{MonospaceMetrics, Vec2 as UiVec2};

/// The block of `gui_play`: a named sprite with the module's `Counter`.
const SCENE: &str = r#"Scene(entities: [
  SceneEntity(id: 1, components: {
    "Name": ("Block"),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Sprite": (size: (4.0, 3.0), color: (r: 1.0, g: 0.0, b: 0.0, a: 1.0)),
  }, dynamic: {"Counter": {"v": 0.0}}),
])"#;

/// A camera far to the right of the block: what is picked in Play is what this
/// camera shows, not the editor's fitted view.
const CAMERA: &str = r#"  SceneEntity(id: 2, components: {
    "Name": ("Cam"),
    "Transform": (translation: (100.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Camera": (orthographic: true, ortho_height: 10.0, fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0),
  }),
])"#;

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new(scene: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Project::create(&dir.path().join("game"), "toy").unwrap();
        std::fs::write(dir.path().join("game/scenes/main.scene"), scene).unwrap();
        std::fs::write(dir.path().join("counter.wat"), common::counter_module()).unwrap();
        Self { dir }
    }

    fn playing(&self) -> EditorState {
        let mut state = EditorState::open(Project::open(&self.dir.path().join("game")).unwrap())
            .unwrap()
            .with_module_override(self.dir.path().join("counter.wat"));
        state.play();
        assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
        state
    }
}

fn with_camera() -> String {
    SCENE.replace("])", CAMERA)
}

fn sprite(size: f32, color: Color) -> Sprite {
    Sprite {
        size: Vec2::splat(size),
        color,
        ..Default::default()
    }
}

/// Spawns into the running world as a module would.
fn spawn(state: &mut EditorState, name: Option<&str>, at: Vec3) -> Entity {
    let world = state.runtime_mut().expect("playing").world_mut();
    let mut e = world.spawn((
        Transform::from_xyz(at.x, at.y, at.z),
        sprite(1.0, Color::WHITE),
    ));
    if let Some(name) = name {
        e.insert(EntityName::new(name));
    }
    e.id()
}

fn field(rows: &[InspectorRow], component: &str, field: &str) -> Option<String> {
    let mut current = "";
    for row in rows {
        match row {
            InspectorRow::Component { name, .. } => current = name,
            InspectorRow::Field { name, value } if current == component && name == field => {
                return Some(value.clone());
            }
            _ => {}
        }
    }
    None
}

#[test]
fn the_live_list_shows_the_running_world_sorted_by_id_with_names_and_components() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    let a = spawn(&mut state, Some("Goblin"), Vec3::ZERO);
    let b = spawn(&mut state, None, Vec3::ZERO);
    let list = state.live_list();
    // The scene's block and the two spawned entities; resources are not entities here.
    assert_eq!(list.total, 3, "{:?}", list.rows);
    assert_eq!(list.matched, 3);
    let ids: Vec<u32> = list.rows.iter().map(|r| r.id).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);
    let block = &list.rows[0];
    assert_eq!(block.label(), "Block");
    assert!(block.components.iter().any(|c| c == "Counter"), "{block:?}");
    assert!(block.components.iter().any(|c| c == "Sprite"));
    let goblin = list.rows.iter().find(|r| r.entity == a).unwrap();
    assert_eq!(goblin.label(), "Goblin");
    let unnamed = list.rows.iter().find(|r| r.entity == b).unwrap();
    assert_eq!(unnamed.label(), format!("Entity {}", unnamed.id));
    assert!(
        unnamed.summary().contains("Sprite"),
        "{}",
        unnamed.summary()
    );
    // The scene's own list is unchanged.
    assert_eq!(state.entities().len(), 1);
}

#[test]
fn the_live_list_filters_by_text_and_by_component() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    spawn(&mut state, Some("Goblin"), Vec3::ZERO);
    spawn(&mut state, Some("goblin king"), Vec3::ZERO);
    spawn(&mut state, Some("Chest"), Vec3::ZERO);
    state.set_live_search("GOB");
    let list = state.live_list();
    assert_eq!((list.total, list.matched), (4, 2));
    assert!(
        list.rows
            .iter()
            .all(|r| r.label().to_lowercase().contains("gob"))
    );
    state.set_live_search("");
    state.set_live_component("counter");
    let list = state.live_list();
    assert_eq!(list.matched, 1);
    assert_eq!(list.rows[0].label(), "Block");
    // Both filters at once.
    state.set_live_search("chest");
    assert_eq!(state.live_list().matched, 0);
}

#[test]
fn three_thousand_entities_are_paged_and_the_hierarchy_stays_small() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    {
        let world = state.runtime_mut().unwrap().world_mut();
        for i in 0..3000 {
            world.spawn((
                Transform::from_xyz(i as f32, 0.0, 0.0),
                sprite(1.0, Color::WHITE),
            ));
        }
    }
    let list = state.live_list();
    assert_eq!(list.total, 3001);
    assert_eq!(list.rows.len(), LIVE_PAGE);
    assert_eq!(list.first, 0);
    state.live_page(1);
    let next = state.live_list();
    assert_eq!(next.first, LIVE_PAGE);
    assert_ne!(next.rows[0].entity, list.rows[0].entity);
    // Far past the end clamps to the last page.
    state.live_page(1000);
    let last = state.live_list();
    assert_eq!(last.first + last.rows.len(), 3001);

    let gui = EditorGui::new(state);
    let rows = count_nodes(&gui.document().root, "live:");
    assert!(rows <= LIVE_PAGE, "{rows} rows in the hierarchy");
    assert!(
        text_of(&gui, "live_count").contains("3001"),
        "{}",
        text_of(&gui, "live_count")
    );
}

fn count_nodes(node: &ymer_ui::Node, prefix: &str) -> usize {
    let own = node.id.starts_with(prefix) as usize;
    own + node
        .children
        .iter()
        .map(|c| count_nodes(c, prefix))
        .sum::<usize>()
}

fn text_of(gui: &EditorGui, id: &str) -> String {
    gui.document()
        .find(id)
        .unwrap_or_else(|| panic!("no node {id}"))
        .kind
        .text()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn the_live_inspector_shows_current_engine_and_module_values() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    let goblin = spawn(&mut state, Some("Goblin"), Vec3::new(3.0, 0.0, 0.0));
    state.select_live(goblin);
    assert_eq!(state.live_selected(), Some(goblin));
    let rows = state.inspector_rows();
    let at = field(&rows, "Transform", "translation").expect("a translation row");
    assert!(at.starts_with("[3.0"), "{at}");
    // The world changes; the next read shows it.
    state
        .runtime_mut()
        .unwrap()
        .world_mut()
        .get_mut::<Transform>(goblin)
        .unwrap()
        .translation
        .x = 7.0;
    let at = field(&state.inspector_rows(), "Transform", "translation").unwrap();
    assert!(at.starts_with("[7.0"), "{at}");

    // The module's component on the scene's block, after the game ran.
    let block = state.live_list().rows[0].entity;
    state.select_live(block);
    for _ in 0..30 {
        state.step(1.0 / 60.0);
    }
    let v: f32 = field(&state.inspector_rows(), "Counter", "v")
        .unwrap()
        .parse()
        .unwrap();
    assert!((v - 0.5).abs() < 1e-3, "{v}");
    // The inspector panel shows it, read-only (no edit widgets).
    let gui = EditorGui::new(state);
    assert_eq!(text_of(&gui, "inspector:title"), "Block");
    assert!(gui.document().find("field:Counter.v").is_some());
    assert_eq!(count_nodes(&gui.document().root, "edit:"), 0);
}

#[test]
fn a_selected_entity_that_despawns_shows_despawned() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    let goblin = spawn(&mut state, Some("Goblin"), Vec3::ZERO);
    state.select_live(goblin);
    state.runtime_mut().unwrap().world_mut().despawn(goblin);
    state.step(1.0 / 60.0);
    assert!(state.live_selection_despawned());
    assert!(state.inspector_rows().is_empty());
    let mut gui = EditorGui::new(state);
    gui.rebuild();
    let title = text_of(&gui, "inspector:title");
    assert!(
        title.contains("Goblin") && title.contains("despawned"),
        "{title}"
    );
}

#[test]
fn selecting_a_scene_entity_while_playing_selects_its_running_entity() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    state.select(0);
    let block = state.live_list().rows[0].entity;
    assert_eq!(state.live_selected(), Some(block));
    // Stopping leaves the edited scene and its hierarchy as they were.
    state.stop();
    assert_eq!(state.selected(), Some(0));
    let gui = EditorGui::new(state);
    assert!(gui.document().find("entity:0").is_some());
    assert_eq!(count_nodes(&gui.document().root, "live:"), 0);
}

fn counter(state: &EditorState) -> f32 {
    let world = state.runtime().unwrap().world();
    world
        .iter_entities()
        .find_map(
            |e| match e.get::<DynamicComponent>()?.get("Counter")?.get("v") {
                Some(DynamicValue::F32(v)) => Some(*v),
                _ => None,
            },
        )
        .unwrap()
}

#[test]
fn pause_stops_stepping_and_step_advances_exactly_one_frame_with_held_keys_held() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    state.step(0.25);
    state.pause();
    assert!(state.is_paused());
    for _ in 0..10 {
        state.step(0.25);
    }
    assert_eq!(state.steps(), 1);
    assert!((counter(&state) - 0.25).abs() < 1e-4);

    state.game_key("KeyD", true);
    state.step_once(0.25);
    assert_eq!(state.steps(), 2);
    assert!((counter(&state) - 0.5).abs() < 1e-4);
    assert!(state.is_paused(), "a step keeps the game paused");
    state.step_once(0.25);
    let input = state
        .runtime()
        .unwrap()
        .world()
        .resource::<ymer_core::Input>()
        .clone();
    assert!(input.is_down("KeyD"), "a held key stays held over steps");
    assert!(!input.just_pressed("KeyD"), "the press was one frame");

    state.resume();
    assert!(!state.is_paused());
    state.step(0.25);
    assert_eq!(state.steps(), 4);
    // Pausing is per run: Play again starts running.
    state.pause();
    state.stop();
    state.play();
    assert!(!state.is_paused());
}

#[test]
fn a_click_in_the_paused_viewport_picks_the_topmost_sprite_through_the_game_camera() {
    let fx = Fixture::new(&with_camera());
    let mut state = fx.playing();
    // Two overlapping sprites where the camera looks; the nearer one (larger z) wins.
    let low = spawn(&mut state, Some("Floor"), Vec3::new(100.0, 0.0, 0.0));
    let high = spawn(&mut state, Some("Monster"), Vec3::new(100.0, 0.0, 1.0));
    state.step(1.0 / 60.0);
    state.pause();
    let mut gui = EditorGui::new(state);
    let m = MonospaceMetrics::default();
    let size = UiVec2::new(1280.0, 720.0);
    let view = gui.rect_of("viewport_view", size, &m).unwrap();
    let centre = UiVec2::new(view.x + view.width * 0.5, view.y + view.height * 0.5);
    gui.game_pointer(centre, size, &m);
    gui.game_button(true);
    gui.click_at(centre, size, &m);
    gui.game_button(false);
    assert_eq!(gui.state().live_selected(), Some(high));
    assert_ne!(gui.state().live_selected(), Some(low));
    let input = gui
        .state()
        .runtime()
        .unwrap()
        .world()
        .resource::<ymer_core::Input>()
        .clone();
    assert!(
        !input.mouse_just_pressed("Left") && !input.mouse_is_down("Left"),
        "a paused game does not get the click"
    );
    // Off every sprite (the block is far left, outside the game camera) clears it.
    let corner = UiVec2::new(view.x + 4.0, view.y + 4.0);
    gui.click_at(corner, size, &m);
    assert_eq!(gui.state().live_selected(), None);
    // The pixel mapping is the camera's: the block at x = 0 is not under the centre
    // as it would be in the editor's own fitted view.
    let (w, h) = (view.width.round() as u32, view.height.round() as u32);
    let at_centre = gui
        .state_mut()
        .pick_live_at(w as f32 * 0.5, h as f32 * 0.5, w, h);
    assert_eq!(at_centre, Some(high));
}

#[test]
fn the_live_panel_buttons_select_pause_and_step() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    let goblin = spawn(&mut state, Some("Goblin"), Vec3::ZERO);
    let mut gui = EditorGui::new(state);
    let m = MonospaceMetrics::default();
    let size = UiVec2::new(1280.0, 720.0);
    let click = |gui: &mut EditorGui, id: &str| {
        let r = gui
            .rect_of(id, size, &m)
            .unwrap_or_else(|| panic!("no {id}"));
        gui.click_at(
            UiVec2::new(r.x + r.width * 0.5, r.y + r.height * 0.5),
            size,
            &m,
        );
    };
    click(&mut gui, &format!("live:{}", goblin.to_bits()));
    assert_eq!(gui.state().live_selected(), Some(goblin));
    assert_eq!(text_of(&gui, "inspector:title"), "Goblin");

    click(&mut gui, "pause");
    assert!(gui.state().is_paused());
    assert_eq!(text_of(&gui, "pause"), "Resume");
    let before = gui.state().steps();
    click(&mut gui, "step");
    assert_eq!(gui.state().steps(), before + 1);
    click(&mut gui, "pause");
    assert!(!gui.state().is_paused());

    // Typing in the search box filters the list.
    click(&mut gui, "live_search");
    gui.type_text("gob", size, &m);
    assert_eq!(gui.state().live_list().matched, 1);
    assert_eq!(count_nodes(&gui.document().root, "live:"), 1);
    assert!(
        gui.keyboard_captured(),
        "keys go to the search box, not the game"
    );
}

#[test]
fn a_page_longer_than_the_panel_scrolls_with_the_wheel() {
    let fx = Fixture::new(SCENE);
    let mut state = fx.playing();
    let last = (0..60)
        .map(|i| spawn(&mut state, Some(&format!("e{i}")), Vec3::ZERO))
        .last()
        .unwrap();
    let mut gui = EditorGui::new(state);
    let m = MonospaceMetrics::default();
    let size = UiVec2::new(1280.0, 720.0);
    let id = format!("live:{}", last.to_bits());
    let list = gui.rect_of("live_scroll", size, &m).unwrap();
    let before = gui.rect_of(&id, size, &m).unwrap();
    assert!(
        before.y > list.y + list.height,
        "the last row starts below the panel"
    );
    let inside = UiVec2::new(list.x + 20.0, list.y + 20.0);
    for _ in 0..40 {
        gui.wheel(inside, 120.0, size, &m);
    }
    gui.rebuild();
    let after = gui.rect_of(&id, size, &m).unwrap();
    assert!(
        after.y + after.height <= list.y + list.height + 1.0,
        "scrolled into view: {after:?} in {list:?}"
    );
    let centre = UiVec2::new(after.x + after.width * 0.5, after.y + after.height * 0.5);
    gui.click_at(centre, size, &m);
    assert_eq!(gui.state().live_selected(), Some(last));
}
