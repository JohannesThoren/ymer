//! Editing a scene: typed field edits with validation, undo/redo, entity
//! operations, saving through the real Scene API, play with unsaved state,
//! viewport picking and live inspector values.

mod common;

use std::path::{Path, PathBuf};

use ymer_core::{Mat4, Quat, Vec2 as V2, Vec3};
use ymer_editor::gui::{
    Bounds, EditorGui, EditorState, InspectorRow, Pickable, PlayState, pick, render_image,
    view_to_world, world_to_view,
};
use ymer_editor::project::Project;
use ymer_scene::Scene;
use ymer_ui::{Key, MonospaceMetrics, Vec2};

/// A tempdir copy of the sandbox project (project file, scenes, textures).
struct Fixture {
    dir: tempfile::TempDir,
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl Fixture {
    fn sandbox() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox");
        std::fs::copy(src.join("project.ymer"), dir.path().join("project.ymer")).unwrap();
        copy_dir(&src.join("scenes"), &dir.path().join("scenes"));
        copy_dir(&src.join("textures"), &dir.path().join("textures"));
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn scene_path(&self) -> PathBuf {
        self.root().join("scenes/main.scene")
    }

    fn state(&self) -> EditorState {
        EditorState::open(Project::open(self.root()).unwrap()).unwrap()
    }
}

fn value_of(state: &EditorState, component: &str, field: &str) -> String {
    let mut in_component = false;
    for row in state.scene_rows() {
        match row {
            InspectorRow::Component { name, .. } => in_component = name == component,
            InspectorRow::Field { name, value } if in_component && name == field => return value,
            _ => {}
        }
    }
    panic!("no {component}.{field} in the inspector");
}

fn labels(state: &EditorState) -> Vec<String> {
    state.entities().iter().map(|e| e.label()).collect()
}

// ------------------------------------------------------------ set_field

#[test]
fn set_field_edits_translation_and_marks_the_scene_dirty() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(0);
    assert!(!state.is_dirty());
    state
        .set_field(0, "Transform", "translation", "1, 2.5, -3")
        .unwrap();
    assert_eq!(
        value_of(&state, "Transform", "translation"),
        "[1.0, 2.5, -3.0]"
    );
    assert!(state.is_dirty());
    // Nothing is written until save.
    let on_disk = Scene::load(fx.scene_path()).unwrap();
    assert!(
        on_disk.entities[0].components["Transform"]
            .get_ron()
            .contains("0.0")
    );
}

#[test]
fn set_field_accepts_brackets_and_a_single_component() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(0);
    state
        .set_field(0, "Transform", "scale", "[2, 3, 4]")
        .unwrap();
    assert_eq!(value_of(&state, "Transform", "scale"), "[2.0, 3.0, 4.0]");
    state.set_field(0, "Transform", "scale.1", "0.5").unwrap();
    assert_eq!(value_of(&state, "Transform", "scale"), "[2.0, 0.5, 4.0]");
}

#[test]
fn rotation_is_edited_as_euler_degrees_or_a_quaternion() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(0);
    state
        .set_field(0, "Transform", "rotation_euler", "0, 0, 90")
        .unwrap();
    let text = value_of(&state, "Transform", "rotation");
    let q: Vec<f32> = text
        .trim_matches(|c| c == '[' || c == ']')
        .split(", ")
        .map(|v| v.parse().unwrap())
        .collect();
    let expected = Quat::from_rotation_z(90f32.to_radians());
    assert!(
        (q[2] - expected.z).abs() < 1e-4 && (q[3] - expected.w).abs() < 1e-4,
        "{q:?}"
    );
    // A quaternion is normalised.
    state
        .set_field(0, "Transform", "rotation", "0, 0, 0, 2")
        .unwrap();
    assert_eq!(
        value_of(&state, "Transform", "rotation"),
        "[0.0, 0.0, 0.0, 1.0]"
    );
}

#[test]
fn name_and_sprite_fields_are_editable() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(1);
    state.set_field(1, "Name", "value", "Falcon").unwrap();
    assert_eq!(labels(&state)[1], "Falcon");
    state.set_field(1, "Sprite", "size", "3, 4").unwrap();
    assert_eq!(value_of(&state, "Sprite", "size"), "[3.0, 4.0]");
    state.set_field(1, "Sprite", "color.3", "0.5").unwrap();
    state
        .set_field(1, "Sprite", "texture", "textures/checker.png")
        .unwrap();
    assert_eq!(
        value_of(&state, "Sprite", "texture"),
        "\"textures/checker.png\""
    );
    assert!(value_of(&state, "Sprite", "color").contains("a: 0.5"));
}

#[test]
fn dynamic_component_fields_keep_their_json_shape() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(1);
    state.set_field(1, "Position", "pos", "1, 2, 3").unwrap();
    assert_eq!(value_of(&state, "Position", "pos"), "[1.0, 2.0, 3.0]");
    state.set_field(1, "Position", "pos.2", "-7.5").unwrap();
    assert_eq!(value_of(&state, "Position", "pos"), "[1.0, 2.0, -7.5]");
    state.set_field(1, "Lifetime", "seconds", "5").unwrap();
    assert_eq!(value_of(&state, "Lifetime", "seconds"), "5.0");
}

#[test]
fn invalid_edits_report_in_english_and_change_nothing() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    let before = state.scene_rows();
    let cases: &[(usize, &str, &str, &str, &str)] = &[
        (0, "Transform", "translation", "1, 2", "3 numbers"),
        (0, "Transform", "translation", "a, b, c", "not a number"),
        (0, "Transform", "translation", "1, 2, inf", "finite"),
        (0, "Transform", "translation.3", "1", "no element 3"),
        (0, "Transform", "scale", "1, 0, 1", "must not be 0"),
        (0, "Transform", "rotation", "0, 0, 0, 0", "zero"),
        (0, "Transform", "colour", "1", "no field"),
        (0, "Sprite", "size", "-1, 2", "negative"),
        (0, "Sprite", "columns", "1.5", "whole number"),
        (0, "Sprite", "columns", "0", "at least 1"),
        (0, "Position", "pos", "1, 2", "3 numbers"),
        (1, "Lifetime", "seconds", "soon", "not a number"),
        (0, "Position", "speed", "1", "no field"),
        (0, "Camera", "fov", "1", "no component"),
        (0, "Name", "value", "x", "no component"), /* placeholder replaced below */
        (9, "Name", "value", "x", "no entity"),
    ];
    for (index, component, field, text, expect) in cases {
        if *component == "Name" && *index == 0 {
            continue;
        }
        let err = state.set_field(*index, component, field, text).unwrap_err();
        assert!(err.contains(expect), "{component}.{field}={text}: {err}");
        assert!(state.status().contains(&err), "status: {}", state.status());
        assert_eq!(state.scene_rows().len(), before.len());
    }
    assert_eq!(state.scene_rows(), before);
    assert!(!state.is_dirty());
    assert!(!state.can_undo());
}

#[test]
fn setting_the_same_value_leaves_the_scene_clean() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state
        .set_field(0, "Transform", "translation", "0, 0, 0")
        .unwrap();
    assert!(!state.is_dirty());
    assert!(!state.can_undo());
}

// ------------------------------------------------------------ undo/redo

#[test]
fn undo_and_redo_restore_edits_and_the_clean_state() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.select(0);
    state
        .set_field(0, "Transform", "translation", "1, 1, 1")
        .unwrap();
    state.set_field(0, "Name", "value", "Hero").unwrap();
    assert_eq!(labels(&state)[0], "Hero");
    assert!(state.undo());
    assert_eq!(labels(&state)[0], "Walker");
    assert!(state.is_dirty());
    assert!(state.undo());
    assert_eq!(
        value_of(&state, "Transform", "translation"),
        "[0.0, 0.0, 0.0]"
    );
    assert!(!state.is_dirty(), "back at the loaded state");
    assert!(!state.undo());
    assert!(state.redo());
    assert!(state.redo());
    assert_eq!(labels(&state)[0], "Hero");
    assert!(!state.redo());
    // A new edit drops the redo history.
    state.undo();
    state.set_field(0, "Name", "value", "Other").unwrap();
    assert!(!state.can_redo());
}

#[test]
fn the_history_is_bounded() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    for i in 0..300 {
        state
            .set_field(0, "Name", "value", &format!("n{i}"))
            .unwrap();
    }
    assert_eq!(state.history_len(), 200);
    for _ in 0..200 {
        assert!(state.undo());
    }
    assert!(!state.undo());
    assert_eq!(labels(&state)[0], "n99");
}

#[test]
fn add_entity_creates_a_named_transform_entity_and_undoes() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    let index = state.add_entity().unwrap();
    assert_eq!(index, 4);
    assert_eq!(state.entities().len(), 5);
    assert_eq!(state.entities()[4].label(), "Entity 4");
    assert_eq!(state.selected(), Some(4));
    assert_eq!(value_of(&state, "Transform", "scale"), "[1.0, 1.0, 1.0]");
    // Ids stay unique.
    let ids: std::collections::BTreeSet<u32> = state.entities().iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 5);
    assert!(state.is_dirty());
    assert!(state.undo());
    assert_eq!(state.entities().len(), 4);
    assert!(!state.is_dirty());
    assert!(state.redo());
    assert_eq!(state.entities().len(), 5);
    assert_eq!(state.entities()[4].label(), "Entity 4");
}

#[test]
fn duplicate_copies_components_and_undoes() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    let copy = state.duplicate_entity(1).unwrap();
    assert_eq!(copy, 4);
    assert_eq!(state.entities()[4].label(), "Drifter (copy)");
    assert_eq!(state.selected(), Some(4));
    assert_eq!(value_of(&state, "Velocity", "vel"), "[0.0, -0.5, 0.25]");
    assert_ne!(state.entities()[4].id, state.entities()[1].id);
    state.undo();
    assert_eq!(state.entities().len(), 4);
    assert_eq!(labels(&state), ["Walker", "Drifter", "Marker", "Timer"]);
}

#[test]
fn delete_removes_the_entity_with_its_children_and_undoes() {
    let fx = Fixture::sandbox();
    std::fs::write(
        fx.scene_path(),
        r#"Scene(entities: [
  SceneEntity(id: 1, components: {"Name": ("Root")}),
  SceneEntity(id: 2, parent: Some(1), components: {"Name": ("Child")}, dynamic: {"Hp": {"v": 5}}),
  SceneEntity(id: 3, components: {"Name": ("Other")}),
])"#,
    )
    .unwrap();
    let mut state = fx.state();
    state.select(0);
    state.delete_entity(0).unwrap();
    assert_eq!(labels(&state), ["Other"]);
    assert_eq!(state.selected(), None);
    assert!(state.undo());
    assert_eq!(labels(&state), ["Root", "Child", "Other"]);
    assert_eq!(state.entities()[1].parent, Some(1));
    state.select(1);
    assert_eq!(value_of(&state, "Hp", "v"), "5");
    assert!(state.redo());
    assert_eq!(labels(&state), ["Other"]);
    assert!(state.delete_entity(5).unwrap_err().contains("no entity"));
}

// ------------------------------------------------------------ save

#[test]
fn save_writes_the_edited_scene_and_clears_the_dirty_flag() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state
        .set_field(0, "Transform", "translation", "9, 8, 7")
        .unwrap();
    state.set_field(1, "Position", "pos", "4, 5, 6").unwrap();
    state.set_field(2, "Name", "value", "Stone").unwrap();
    state.duplicate_entity(3).unwrap();
    state.add_entity().unwrap();
    state.save().unwrap();
    assert!(!state.is_dirty());
    assert!(state.status().contains("Saved"), "{}", state.status());

    let scene = Scene::load(fx.scene_path()).unwrap();
    assert_eq!(scene.entities.len(), 6);
    assert!(
        scene.entities[0].components["Transform"]
            .get_ron()
            .contains("9.0")
    );
    assert_eq!(
        scene.entities[1].dynamic["Position"]
            .get_ron()
            .replace(' ', ""),
        "{\"pos\":[4.0,5.0,6.0]}"
    );
    assert_eq!(
        scene.entities[3].dynamic["Lifetime"]
            .get_ron()
            .replace(' ', ""),
        "{\"seconds\":10.0}"
    );
    assert_eq!(
        scene.entities[4].dynamic["Lifetime"]
            .get_ron()
            .replace(' ', ""),
        "{\"seconds\":10.0}"
    );

    // Reopening gives the same entities and values.
    let mut again = fx.state();
    again.select(1);
    assert_eq!(
        labels(&again),
        [
            "Walker",
            "Drifter",
            "Stone",
            "Timer",
            "Timer (copy)",
            "Entity 5"
        ]
    );
    assert_eq!(value_of(&again, "Position", "pos"), "[4.0, 5.0, 6.0]");
    again.select(0);
    assert_eq!(
        value_of(&again, "Transform", "translation"),
        "[9.0, 8.0, 7.0]"
    );
}

#[test]
fn save_failures_are_reported_and_keep_the_dirty_flag() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.set_field(0, "Name", "value", "X").unwrap();
    std::fs::remove_dir_all(fx.root().join("scenes")).unwrap();
    let err = state.save().unwrap_err();
    assert!(err.contains("Save failed"), "{err}");
    assert!(state.is_dirty());
}

#[test]
fn undoing_past_a_save_makes_the_scene_dirty_again() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.set_field(0, "Name", "value", "A").unwrap();
    state.save().unwrap();
    assert!(!state.is_dirty());
    state.undo();
    assert!(state.is_dirty());
    state.redo();
    assert!(!state.is_dirty());
}

// ------------------------------------------------------------ play

fn playing_fixture() -> (Fixture, PathBuf) {
    let fx = Fixture::sandbox();
    std::fs::write(
        fx.scene_path(),
        r#"Scene(entities: [
  SceneEntity(id: 1, components: {
    "Name": ("Block"),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Sprite": (size: (4.0, 3.0), color: (r: 1.0, g: 0.0, b: 0.0, a: 1.0)),
  }, dynamic: {"Counter": {"v": 0.0}}),
])"#,
    )
    .unwrap();
    let module = fx.root().join("counter.wat");
    std::fs::write(&module, common::counter_module()).unwrap();
    (fx, module)
}

fn runtime_counters(state: &EditorState) -> Vec<f32> {
    use ymer_scene::{DynamicComponent, DynamicValue};
    let world = state.runtime().expect("playing").world();
    let mut found = Vec::new();
    for entity in world.iter_entities() {
        if let Some(DynamicValue::F32(v)) = entity
            .get::<DynamicComponent>()
            .and_then(|d| d.get("Counter"))
            .and_then(|c| c.get("v"))
        {
            found.push(*v);
        }
    }
    found
}

#[test]
fn play_uses_the_unsaved_edited_scene() {
    let (fx, module) = playing_fixture();
    let mut state = fx.state().with_module_override(&module);
    state.set_field(0, "Counter", "v", "5").unwrap();
    state.add_entity().unwrap();
    state.set_field(1, "Counter", "v", "1").unwrap_err(); // the new entity has no Counter
    assert!(state.is_dirty());
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    assert_eq!(runtime_counters(&state), vec![5.0]);
    // The file on disk was not touched.
    let on_disk = std::fs::read_to_string(fx.scene_path()).unwrap();
    assert!(on_disk.contains(r#""Counter": {"v": 0.0}"#));
    assert!(state.is_dirty(), "playing does not save");
    // The running world has the added entity too.
    let named = state.runtime().unwrap().world().iter_entities().count();
    assert!(named >= 2);
}

#[test]
fn editing_is_refused_while_playing() {
    let (fx, module) = playing_fixture();
    let mut state = fx.state().with_module_override(&module);
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    let err = state.set_field(0, "Name", "value", "X").unwrap_err();
    assert!(err.contains("Stop the game"), "{err}");
    assert!(state.add_entity().is_err());
    assert!(state.delete_entity(0).is_err());
    assert!(!state.undo());
    assert!(state.save().unwrap_err().contains("Stop the game"));
    assert!(!state.is_dirty());
}

#[test]
fn the_inspector_shows_live_values_while_playing() {
    let (fx, module) = playing_fixture();
    let mut state = fx.state().with_module_override(&module);
    state.select(0);
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    let counter = |state: &EditorState| -> f32 {
        let rows = state.inspector_rows();
        let at = rows
            .iter()
            .position(|r| matches!(r, InspectorRow::Field { name, .. } if name == "v"))
            .expect("a v field");
        match &rows[at] {
            InspectorRow::Field { value, .. } => value.parse().unwrap(),
            _ => unreachable!(),
        }
    };
    assert_eq!(counter(&state), 0.0);
    for _ in 0..60 {
        state.step(1.0 / 60.0);
    }
    assert!((counter(&state) - 1.0).abs() < 1e-3, "{}", counter(&state));
    // The edited scene still says 0.
    assert_eq!(value_of(&state, "Counter", "v"), "0.0");
    state.step(1.0);
    assert!((counter(&state) - 2.0).abs() < 1e-3);
    state.stop();
    assert_eq!(counter(&state), 0.0);
}

// ------------------------------------------------------------ picking

fn quad(index: usize, x: f32, y: f32, z: f32, w: f32, h: f32) -> Pickable {
    Pickable {
        index,
        size: V2::new(w, h),
        world: Mat4::from_translation(Vec3::new(x, y, z)),
    }
}

#[test]
fn pick_hits_inside_a_sprite_and_misses_outside() {
    let items = [quad(0, 0.0, 0.0, 0.0, 2.0, 2.0)];
    assert_eq!(pick(&items, V2::new(0.9, -0.9)), Some(0));
    assert_eq!(pick(&items, V2::new(1.1, 0.0)), None);
    assert_eq!(pick(&[], V2::ZERO), None);
}

#[test]
fn pick_prefers_the_nearest_z_then_the_later_entity() {
    let items = [
        quad(0, 0.0, 0.0, 0.0, 4.0, 4.0),
        quad(1, 0.0, 0.0, 1.0, 2.0, 2.0),
        quad(2, 0.0, 0.0, 1.0, 2.0, 2.0),
    ];
    assert_eq!(pick(&items, V2::new(0.5, 0.5)), Some(2));
    assert_eq!(pick(&items, V2::new(1.5, 0.0)), Some(0));
}

#[test]
fn pick_follows_rotation_and_scale() {
    let rotated = Pickable {
        index: 3,
        size: V2::new(4.0, 1.0),
        world: Mat4::from_rotation_translation(
            Quat::from_rotation_z(90f32.to_radians()),
            Vec3::ZERO,
        ),
    };
    // Rotated a quarter turn, the wide sprite is tall.
    assert_eq!(pick(&[rotated], V2::new(0.0, 1.8)), Some(3));
    assert_eq!(pick(&[rotated], V2::new(1.8, 0.0)), None);
    let scaled = Pickable {
        index: 4,
        size: V2::new(1.0, 1.0),
        world: Mat4::from_scale(Vec3::new(4.0, 1.0, 1.0)),
    };
    assert_eq!(pick(&[scaled], V2::new(1.9, 0.0)), Some(4));
    assert_eq!(pick(&[scaled], V2::new(0.0, 0.7)), None);
    // A degenerate (zero scale) sprite never hits.
    let flat = Pickable {
        index: 5,
        size: V2::ONE,
        world: Mat4::from_scale(Vec3::ZERO),
    };
    assert_eq!(pick(&[flat], V2::ZERO), None);
}

#[test]
fn view_mapping_round_trips_and_is_y_up() {
    let bounds = Some(Bounds {
        min: V2::new(-4.0, -2.0),
        max: V2::new(4.0, 2.0),
    });
    let (w, h) = (800, 600);
    let centre = view_to_world(bounds, w, h, V2::new(400.0, 300.0));
    assert!(centre.length() < 1e-4, "{centre:?}");
    let up = view_to_world(bounds, w, h, V2::new(400.0, 100.0));
    assert!(up.y > 0.0, "screen y grows downwards, world y upwards");
    let p = V2::new(1.5, -0.75);
    let back = view_to_world(bounds, w, h, world_to_view(bounds, w, h, p));
    assert!((back - p).length() < 1e-4);
}

#[test]
fn pick_at_finds_the_sprite_under_a_pixel() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    for index in 0..4 {
        let (x, y) = state.entity_pixel(index, 900, 600).unwrap();
        assert_eq!(state.pick_at(x, y, 900, 600), Some(index), "entity {index}");
    }
    assert_eq!(state.pick_at(2.0, 2.0, 900, 600), None);
}

#[test]
fn the_selection_outline_follows_the_selected_entity() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    assert!(state.selection_outline(900, 600).is_none());
    state.select(2);
    let corners = state.selection_outline(900, 600).unwrap();
    let (cx, cy) = state.entity_pixel(2, 900, 600).unwrap();
    let mean = corners
        .iter()
        .fold((0.0, 0.0), |a, c| (a.0 + c.0 / 4.0, a.1 + c.1 / 4.0));
    assert!((mean.0 - cx).abs() < 1.0 && (mean.1 - cy).abs() < 1.0);
}

#[test]
fn the_selected_entity_is_outlined_in_the_rendered_viewport() {
    let fx = Fixture::sandbox();
    let plain = render_image(fx.state(), 1280, 720).unwrap().1;
    let mut state = fx.state();
    state.select(2);
    let outlined = render_image(state, 1280, 720).unwrap().1;
    let differing = plain
        .pixels()
        .zip(outlined.pixels())
        .filter(|(a, b)| a != b)
        .count();
    // The hierarchy highlight and inspector also change; the frame is at least ~100 px.
    assert!(differing > 300, "{differing}");
}

// ------------------------------------------------------------ GUI

fn gui(fx: &Fixture) -> (EditorGui, MonospaceMetrics, Vec2) {
    (
        EditorGui::new(fx.state()),
        MonospaceMetrics::default(),
        Vec2::new(1280.0, 720.0),
    )
}

fn click(gui: &mut EditorGui, id: &str, m: &MonospaceMetrics, size: Vec2) {
    let rect = gui
        .rect_of(id, size, m)
        .unwrap_or_else(|| panic!("no node {id}"));
    gui.click_at(rect.center(), size, m);
}

#[test]
fn hierarchy_buttons_add_duplicate_and_delete() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    click(&mut gui, "entity_add", &m, size);
    assert_eq!(gui.state().entities().len(), 5);
    assert_eq!(gui.state().selected(), Some(4));
    click(&mut gui, "entity_duplicate", &m, size);
    assert_eq!(gui.state().entities().len(), 6);
    click(&mut gui, "entity_delete", &m, size);
    assert_eq!(gui.state().entities().len(), 5);
    assert!(gui.document().find("entity:4").is_some());
    assert!(gui.document().find("entity:5").is_none());
}

#[test]
fn keyboard_shortcuts_undo_redo_and_save() {
    let fx = Fixture::sandbox();
    let (mut gui, _, _) = gui(&fx);
    gui.state_mut()
        .set_field(0, "Name", "value", "Hero")
        .unwrap();
    assert!(gui.shortcut('z', true, false));
    assert_eq!(gui.state().entities()[0].label(), "Walker");
    assert!(gui.shortcut('y', true, false));
    assert_eq!(gui.state().entities()[0].label(), "Hero");
    assert!(gui.shortcut('z', true, false));
    assert!(gui.shortcut('z', true, true), "Ctrl+Shift+Z redoes");
    assert_eq!(gui.state().entities()[0].label(), "Hero");
    assert!(!gui.shortcut('q', true, false));
    assert!(gui.shortcut('s', true, false));
    assert!(!gui.state().is_dirty());
    assert!(
        Scene::load(fx.scene_path()).unwrap().entities[0].components["Name"]
            .get_ron()
            .contains("Hero")
    );
}

#[test]
fn the_save_button_saves_and_the_dirty_marker_follows() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    assert!(!gui.state().summary().contains('*'));
    gui.state_mut()
        .set_field(0, "Name", "value", "Hero")
        .unwrap();
    gui.rebuild();
    assert!(gui.state().summary().contains('*'));
    let title = gui
        .document()
        .find("project_name")
        .unwrap()
        .kind
        .text()
        .unwrap()
        .to_string();
    assert!(title.ends_with('*'), "{title}");
    click(&mut gui, "save", &m, size);
    assert!(!gui.state().is_dirty());
    let title = gui
        .document()
        .find("project_name")
        .unwrap()
        .kind
        .text()
        .unwrap()
        .to_string();
    assert!(!title.contains('*'), "{title}");
}

#[test]
fn typing_in_an_inspector_field_edits_the_scene() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    gui.select(0);
    click(&mut gui, "edit:Transform.translation.0", &m, size);
    gui.type_text("7.5", size, &m);
    gui.press_key(Key::Enter, size, &m);
    assert!(gui.state().is_dirty());
    assert_eq!(
        value_of(gui.state(), "Transform", "translation"),
        "[7.5, 0.0, 0.0]"
    );
    assert!(gui.shortcut('z', true, false));
    assert_eq!(
        value_of(gui.state(), "Transform", "translation"),
        "[0.0, 0.0, 0.0]"
    );
}

#[test]
fn typing_a_name_commits_on_enter_and_names_the_row() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    gui.select(0);
    click(&mut gui, "edit:Name.value", &m, size);
    // Typing alone changes nothing yet.
    gui.type_text("!", size, &m);
    assert_eq!(gui.state().entities()[0].label(), "Walker");
    gui.press_key(Key::Enter, size, &m);
    assert_eq!(gui.state().entities()[0].label(), "Walker!");
    assert_eq!(gui.state().history_len(), 1);
}

#[test]
fn dragging_a_number_field_is_one_undo_step() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    gui.select(0);
    let rect = gui.rect_of("edit:Transform.scale.0", size, &m).unwrap();
    gui.drag(
        rect.center(),
        rect.center() + Vec2::new(40.0, 0.0),
        size,
        &m,
    );
    let scale = value_of(gui.state(), "Transform", "scale");
    assert!(!scale.starts_with("[1.0,"), "{scale}");
    assert_eq!(gui.state().history_len(), 1);
    assert!(gui.state_mut().undo());
    assert_eq!(
        value_of(gui.state(), "Transform", "scale"),
        "[1.0, 1.0, 1.0]"
    );
}

#[test]
fn clicking_a_sprite_in_the_viewport_selects_it() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui(&fx);
    let view = gui.rect_of("viewport_view", size, &m).unwrap();
    let (w, h) = (view.width.round() as u32, view.height.round() as u32);
    let (x, y) = gui.state_mut().entity_pixel(3, w, h).unwrap();
    let at = Vec2::new(view.x.round() + x, view.y.round() + y);
    gui.click_at(at, size, &m);
    assert_eq!(gui.state().selected(), Some(3));
    // Clicking empty viewport space clears the selection.
    gui.click_at(
        Vec2::new(view.x + 3.0, view.y + view.height - 3.0),
        size,
        &m,
    );
    assert_eq!(gui.state().selected(), None);
}

#[test]
fn inspector_widgets_are_read_only_while_playing() {
    let (fx, module) = playing_fixture();
    let state = fx.state().with_module_override(&module);
    let mut gui = EditorGui::new(state);
    gui.select(0);
    assert!(gui.document().find("edit:Counter.v").is_some());
    gui.state_mut().play();
    gui.rebuild();
    assert!(gui.document().find("edit:Counter.v").is_none());
    assert!(gui.document().find("field:Counter.v").is_some());
}
