//! Code attached to entities: the module schema in the editor while stopped,
//! adding and removing components, and the inspector's Code section.

mod common;

use std::path::{Path, PathBuf};

use common::counter_module;
use ymer_editor::gui::{
    EditorGui, EditorState, InspectorRow, PlayState, SystemMatch, component_is_used,
    describe_system, systems_for_entity, systems_needing_one,
};
use ymer_editor::project::Project;
use ymer_script::Description;
use ymer_ui::{MonospaceMetrics, Vec2};

const SANDBOX_SCHEMA: &str = r#"{
  "components": [
    {"name":"Position","fields":[{"name":"pos","type":"f32x3"}],"default":{"pos":[0.0,0.0,0.0]}},
    {"name":"Velocity","fields":[{"name":"vel","type":"f32x3"}],"default":{"vel":[0.0,0.0,0.0]}},
    {"name":"Lifetime","fields":[{"name":"seconds","type":"f32"}],"default":{"seconds":1.0}}
  ],
  "systems": [
    {"id":0,"name":"movement","reads":["Velocity"],"writes":["Position"]},
    {"id":2,"name":"sync_transform","reads":["Position"],"writes":["Transform"]},
    {"id":1,"name":"lifetime","reads":["Lifetime"],"writes":["Lifetime"]}
  ]
}"#;

const TYPED_SCHEMA: &str = r#"{
  "components": [
    {"name":"Stats","fields":[{"name":"count","type":"u32"},{"name":"delta","type":"i32"},
      {"name":"ratio","type":"f32"},{"name":"cell","type":"u32x2"},{"name":"on","type":"bool"}],
     "default":{"count":0,"delta":0,"ratio":0.0,"cell":[0,0],"on":false}}
  ],
  "systems": []
}"#;

fn schema(json: &str) -> Description {
    Description::from_json(json.as_bytes()).unwrap()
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

/// A tempdir copy of the sandbox project (no Cargo.toml, so nothing can build).
struct Fixture {
    dir: tempfile::TempDir,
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

    fn open(&self) -> EditorState {
        EditorState::open(Project::open(self.root()).unwrap()).unwrap()
    }

    /// Sandbox project with the sandbox schema injected.
    fn state(&self) -> EditorState {
        self.open().with_module_schema(schema(SANDBOX_SCHEMA))
    }
}

fn component_names(state: &EditorState, index: usize) -> Vec<String> {
    state.entity_component_names(index)
}

fn has(state: &EditorState, index: usize, name: &str) -> bool {
    component_names(state, index).iter().any(|n| n == name)
}

fn applied(state: &EditorState, index: usize) -> Vec<String> {
    state
        .entity_systems(index)
        .into_iter()
        .map(|m| m.name)
        .collect()
}

// ---------------------------------------------------- systems_for_entity

#[test]
fn systems_for_entity_lists_the_systems_whose_components_are_all_present() {
    let schema = schema(SANDBOX_SCHEMA);
    let walker = ["Name", "Sprite", "Transform", "Position", "Velocity"];
    let found = systems_for_entity(&schema, &walker);
    let names: Vec<&str> = found.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["movement", "sync_transform"]);
    let movement = &found[0];
    assert_eq!(movement.id, 0);
    assert_eq!(movement.reads, ["Velocity"]);
    assert_eq!(movement.writes, ["Position"]);
    assert!(movement.missing.is_empty());
    assert_eq!(
        describe_system(movement),
        "movement - reads Velocity, writes Position"
    );
}

#[test]
fn a_system_needs_every_component_it_reads_or_writes() {
    let schema = schema(SANDBOX_SCHEMA);
    // Position alone is not enough for sync_transform: it also writes Transform.
    let names = |comps: &[&str]| -> Vec<String> {
        systems_for_entity(&schema, comps)
            .into_iter()
            .map(|m| m.name)
            .collect()
    };
    assert!(names(&["Position"]).is_empty());
    assert_eq!(names(&["Position", "Transform"]), ["sync_transform"]);
    assert_eq!(names(&["Lifetime"]), ["lifetime"]);
    assert!(names(&[]).is_empty());
}

#[test]
fn systems_needing_one_names_the_single_missing_component() {
    let schema = schema(SANDBOX_SCHEMA);
    let marker = ["Name", "Sprite", "Transform", "Position"];
    let near = systems_needing_one(&schema, &marker);
    let summary: Vec<(String, Vec<String>)> = near
        .iter()
        .map(|m| (m.name.clone(), m.missing.clone()))
        .collect();
    assert_eq!(
        summary,
        [
            ("movement".to_string(), vec!["Velocity".to_string()]),
            ("lifetime".to_string(), vec!["Lifetime".to_string()])
        ]
    );
    // Nothing at all: movement and sync_transform miss two components each.
    let near = systems_needing_one(&schema, &[]);
    let names: Vec<&str> = near.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["lifetime"]);
    assert_eq!(near[0].missing, ["Lifetime"]);
}

#[test]
fn a_system_without_components_applies_to_entities_with_a_module_component() {
    let schema = schema(
        r#"{"components":[{"name":"Tag","fields":[],"default":{}}],"systems":[{"id":0,"name":"tick"}]}"#,
    );
    assert!(systems_for_entity(&schema, &["Transform"]).is_empty());
    let found = systems_for_entity(&schema, &["Transform", "Tag"]);
    assert_eq!(found.len(), 1);
    assert_eq!(describe_system(&found[0]), "tick - no components");
}

#[test]
fn a_component_no_system_names_is_unused() {
    let schema = schema(
        r#"{"components":[{"name":"Note","fields":[],"default":{}},
                          {"name":"Lifetime","fields":[{"name":"seconds","type":"f32"}],"default":{"seconds":1.0}}],
            "systems":[{"id":0,"name":"lifetime","reads":["Lifetime"],"writes":[]}]}"#,
    );
    assert!(!component_is_used(&schema, "Note"));
    assert!(component_is_used(&schema, "Lifetime"));
}

#[test]
fn an_entity_reports_its_systems_from_the_scene() {
    let fx = Fixture::sandbox();
    let state = fx.state();
    // 0 Walker (Position, Velocity), 1 Drifter (+ Lifetime), 2 Marker (Position), 3 Timer (Lifetime).
    assert_eq!(applied(&state, 0), ["movement", "sync_transform"]);
    assert_eq!(
        applied(&state, 1),
        ["movement", "sync_transform", "lifetime"]
    );
    assert_eq!(applied(&state, 2), ["sync_transform"]);
    assert_eq!(applied(&state, 3), ["lifetime"]);
    let near: Vec<(String, Vec<String>)> = state
        .entity_systems_nearly(2)
        .into_iter()
        .map(|m: SystemMatch| (m.name, m.missing))
        .collect();
    assert_eq!(
        near[0],
        ("movement".to_string(), vec!["Velocity".to_string()])
    );
    // Without a schema nothing can be said.
    let bare = fx.open();
    assert!(bare.entity_systems(0).is_empty());
    assert!(bare.entity_systems_nearly(0).is_empty());
}

#[test]
fn component_is_unused_reports_module_components_only() {
    let fx = Fixture::sandbox();
    let mut state = fx.open().with_module_schema(schema(
        r#"{"components":[{"name":"Note","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],"systems":[]}"#,
    ));
    state.add_component(0, "Note").unwrap();
    assert!(state.component_is_unused("Note"));
    assert!(
        !state.component_is_unused("Transform"),
        "engine components are never flagged"
    );
    assert!(
        !fx.open().component_is_unused("Note"),
        "no schema, no verdict"
    );
}

// ------------------------------------------------- add / remove component

#[test]
fn add_component_inserts_the_schema_default_and_makes_systems_apply() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    assert!(!has(&state, 2, "Velocity"));
    assert_eq!(applied(&state, 2), ["sync_transform"]);
    state.add_component(2, "Velocity").unwrap();
    assert!(has(&state, 2, "Velocity"));
    assert_eq!(applied(&state, 2), ["movement", "sync_transform"]);
    assert!(state.is_dirty());
    state.select(2);
    let vel = state
        .scene_rows()
        .into_iter()
        .find_map(|r| match r {
            InspectorRow::Field { name, value } if name == "vel" => Some(value),
            _ => None,
        })
        .unwrap();
    assert_eq!(vel, "[0.0, 0.0, 0.0]");
}

#[test]
fn add_component_adds_engine_components_without_a_schema() {
    let fx = Fixture::sandbox();
    let mut state = fx.open();
    let index = state.add_entity().unwrap();
    assert!(!has(&state, index, "Sprite"));
    state.add_component(index, "Sprite").unwrap();
    assert!(has(&state, index, "Sprite"));
    // A Sprite can be edited straight away.
    state.set_field(index, "Sprite", "columns", "2").unwrap();
    state.remove_component(index, "Transform").unwrap();
    state.add_component(index, "Transform").unwrap();
    assert!(has(&state, index, "Transform"));
}

#[test]
fn add_component_errors_leave_the_scene_alone() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    let err = state.add_component(0, "Position").unwrap_err();
    assert!(err.contains("already has Position"), "{err}");
    let err = state.add_component(0, "Nope").unwrap_err();
    assert!(err.contains("no component named Nope"), "{err}");
    let err = state.add_component(9, "Lifetime").unwrap_err();
    assert!(err.contains("no entity 9"), "{err}");
    assert_eq!(state.status(), err);
    assert!(!state.is_dirty());
    assert_eq!(state.history_len(), 0);
    // A module component needs the module's schema.
    let err = fx.open().add_component(0, "Lifetime").unwrap_err();
    assert!(err.contains("Reload code"), "{err}");
}

#[test]
fn add_component_is_undoable_and_redoable() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.add_component(3, "Position").unwrap();
    assert!(state.is_dirty());
    assert!(state.undo());
    assert!(!has(&state, 3, "Position"));
    assert!(!state.is_dirty());
    assert!(state.redo());
    assert!(has(&state, 3, "Position"));
    assert!(state.is_dirty());
}

#[test]
fn remove_component_is_undoable_and_restores_the_values() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.set_field(0, "Velocity", "vel.0", "4").unwrap();
    state.remove_component(0, "Velocity").unwrap();
    assert!(!has(&state, 0, "Velocity"));
    assert_eq!(applied(&state, 0), ["sync_transform"]);
    assert!(state.undo());
    assert!(has(&state, 0, "Velocity"));
    state.select(0);
    let vel = state
        .scene_rows()
        .into_iter()
        .find_map(|r| match r {
            InspectorRow::Field { name, value } if name == "vel" => Some(value),
            _ => None,
        })
        .unwrap();
    assert_eq!(vel, "[4.0, 0.0, 0.0]");
    assert!(state.redo());
    assert!(!has(&state, 0, "Velocity"));
}

#[test]
fn remove_component_errors_and_engine_components() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    let err = state.remove_component(2, "Velocity").unwrap_err();
    assert!(err.contains("has no component Velocity"), "{err}");
    let err = state.remove_component(9, "Velocity").unwrap_err();
    assert!(err.contains("no entity 9"), "{err}");
    assert!(!state.is_dirty());
    state.remove_component(0, "Sprite").unwrap();
    assert!(!has(&state, 0, "Sprite"));
    // The viewport follows: the sprite is gone from the edit world.
    assert!(state.entity_pixel(0, 900, 600).is_none());
    assert!(state.undo());
    assert!(state.entity_pixel(0, 900, 600).is_some());
}

#[test]
fn added_and_removed_components_survive_a_save() {
    let fx = Fixture::sandbox();
    let mut state = fx.state();
    state.add_component(2, "Velocity").unwrap();
    state.remove_component(3, "Lifetime").unwrap();
    state.remove_component(0, "Sprite").unwrap();
    state.save().unwrap();
    assert!(!state.is_dirty());

    let reopened = fx.open();
    assert!(has(&reopened, 2, "Velocity"));
    assert!(!has(&reopened, 3, "Lifetime"));
    assert!(!has(&reopened, 0, "Sprite"));
    assert!(has(&reopened, 0, "Velocity"));
}

#[test]
fn addable_components_lists_what_the_entity_lacks() {
    let fx = Fixture::sandbox();
    let state = fx.state();
    // Marker has Name, Sprite, Transform and Position.
    assert_eq!(state.addable_components(2), ["Velocity", "Lifetime"]);
    // Without a schema only the engine components are offered.
    let bare = fx.open();
    assert!(bare.addable_components(0).is_empty());
    let mut bare = fx.open();
    bare.remove_component(0, "Sprite").unwrap();
    assert_eq!(bare.addable_components(0), ["Sprite"]);
}

#[test]
fn components_cannot_change_while_playing() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(&dir.path().join("game"), "toy").unwrap();
    let scene = dir.path().join("game/scenes/main.scene");
    std::fs::write(
        &scene,
        r#"Scene(entities: [SceneEntity(id: 1, components: {
  "Name": ("A"),
  "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
}, dynamic: {"Counter": {"v": 0.0}})])"#,
    )
    .unwrap();
    let module = dir.path().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let mut state = EditorState::open(Project::open(&dir.path().join("game")).unwrap())
        .unwrap()
        .with_module_override(&module);
    state.reload_module();
    assert!(state.module_schema().is_some(), "{}", state.status());
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());

    let err = state.add_component(0, "Sprite").unwrap_err();
    assert!(err.contains("Stop the game"), "{err}");
    let err = state.remove_component(0, "Counter").unwrap_err();
    assert!(err.contains("Stop the game"), "{err}");
    state.reload_module();
    assert!(
        state.status().contains("Stop the game"),
        "{}",
        state.status()
    );
    assert!(
        state.module_schema().is_some(),
        "a refused reload keeps the schema"
    );
    assert!(!state.is_dirty());
    state.stop();
    state.remove_component(0, "Counter").unwrap();
}

// ---------------------------------------------------------- module schema

#[test]
fn reload_module_reads_the_description_without_starting_a_game() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(&dir.path().join("game"), "toy").unwrap();
    let module = dir.path().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let mut state = EditorState::open(Project::open(&dir.path().join("game")).unwrap())
        .unwrap()
        .with_module_override(&module);
    assert!(
        state.module_schema().is_none(),
        "nothing is loaded before a reload"
    );
    state.reload_module();
    let schema = state
        .module_schema()
        .unwrap_or_else(|| panic!("{}", state.status()));
    assert_eq!(schema.components[0].name, "Counter");
    assert_eq!(schema.systems[0].name, "inc");
    assert!(state.module_error().is_none());
    assert_eq!(state.play_state(), PlayState::Stopped);
    assert!(state.status().contains("1 component"), "{}", state.status());
    let index = state.add_entity().unwrap();
    assert!(
        state
            .addable_components(index)
            .contains(&"Counter".to_string())
    );
}

#[test]
fn a_module_that_fails_to_load_is_reported_not_fatal() {
    let fx = Fixture::sandbox();
    let bad = fx.root().join("bad.wasm");
    std::fs::write(&bad, b"not a module").unwrap();
    let mut state = fx.state().with_module_override(&bad);
    assert!(
        state.module_schema().is_some(),
        "the injected schema is there until a reload"
    );
    state.reload_module();
    assert!(state.module_schema().is_none());
    let error = state.module_error().expect("an error").to_string();
    assert!(!error.is_empty());
    assert!(state.status().starts_with("Code: "), "{}", state.status());
    assert!(state.summary().contains("Code: "));

    // A missing file is an error too.
    let mut state = fx
        .open()
        .with_module_override(fx.root().join("missing.wasm"));
    state.reload_module();
    assert!(state.module_error().unwrap().contains("missing.wasm"));

    // And a project without a Cargo.toml and without an override cannot build.
    let mut state = fx.open();
    state.reload_module();
    assert!(
        state.module_error().unwrap().contains("Cargo.toml"),
        "{:?}",
        state.module_error()
    );
}

#[test]
fn set_field_validates_module_fields_against_the_schema() {
    let fx = Fixture::sandbox();
    let mut state = fx.open().with_module_schema(schema(TYPED_SCHEMA));
    state.add_component(0, "Stats").unwrap();
    let before = state.history_len();

    for (field, text, expect) in [
        ("count", "-1", "between 0 and 4294967295"),
        ("count", "4294967296", "between 0 and 4294967295"),
        ("count", "3.5", "whole number"),
        ("delta", "2147483648", "between -2147483648 and 2147483647"),
        ("delta", "x", "whole number"),
        ("ratio", "1e40", "out of range for f32"),
        ("ratio", "nan", "finite number"),
        ("ratio", "abc", "not a number"),
        ("cell.2", "1", "no element 2"),
        ("cell", "1", "expects 2 numbers"),
        ("cell.0", "-3", "between 0 and 4294967295"),
        ("on", "maybe", "true or false"),
        ("ghost", "1", "no field ghost"),
    ] {
        let err = state.set_field(0, "Stats", field, text).unwrap_err();
        assert!(err.contains(expect), "{field} = {text}: {err}");
    }
    assert_eq!(state.history_len(), before, "failed edits are not recorded");

    state.set_field(0, "Stats", "count", "4294967295").unwrap();
    state.set_field(0, "Stats", "delta", "-2147483648").unwrap();
    state.set_field(0, "Stats", "ratio", "0.25").unwrap();
    state.set_field(0, "Stats", "cell", "3, 4").unwrap();
    state.set_field(0, "Stats", "on", "true").unwrap();
    state.select(0);
    let text: Vec<String> = state
        .scene_rows()
        .into_iter()
        .filter_map(|r| match r {
            InspectorRow::Field { name, value }
                if ["count", "delta", "cell", "on"].contains(&name.as_str()) =>
            {
                Some(format!("{name}={value}"))
            }
            _ => None,
        })
        .collect();
    assert!(text.contains(&"count=4294967295".to_string()), "{text:?}");
    assert!(text.contains(&"delta=-2147483648".to_string()), "{text:?}");
    assert!(text.contains(&"cell=[3, 4]".to_string()), "{text:?}");
    assert!(text.contains(&"on=true".to_string()), "{text:?}");
}

#[test]
fn integer_fields_written_as_floats_in_the_scene_are_still_edited_as_integers() {
    // The scene file says 3.0 where the schema says u32: the schema wins.
    let fx = Fixture::sandbox();
    let mut state = fx.open().with_module_schema(schema(TYPED_SCHEMA));
    state.add_component(0, "Stats").unwrap();
    assert!(state.set_field(0, "Stats", "count", "7").is_ok());
    assert!(state.set_field(0, "Stats", "count", "7.0").is_err());
}

// --------------------------------------------------------------- the GUI

fn gui_for(fx: &Fixture) -> (EditorGui, MonospaceMetrics, Vec2) {
    (
        EditorGui::new(fx.state()),
        MonospaceMetrics::default(),
        Vec2::new(1280.0, 720.0),
    )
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

fn has_node(gui: &EditorGui, id: &str) -> bool {
    gui.document().find(id).is_some()
}

/// Opens a dropdown with a click and clicks its option `index`.
fn choose(gui: &mut EditorGui, id: &str, index: usize, size: Vec2, m: &MonospaceMetrics) {
    let rect = gui
        .rect_of(id, size, m)
        .unwrap_or_else(|| panic!("no node {id}"));
    gui.click_at(rect.center(), size, m);
    let row = rect.height;
    gui.click_at(
        Vec2::new(
            rect.x + rect.width / 2.0,
            rect.bottom() + row * index as f32 + row / 2.0,
        ),
        size,
        m,
    );
}

#[test]
fn the_inspector_has_a_code_section_with_the_applying_systems() {
    let fx = Fixture::sandbox();
    let (mut gui, _, _) = gui_for(&fx);
    gui.select(0);
    assert_eq!(
        text_of(&gui, "code:movement"),
        "movement - reads Velocity, writes Position"
    );
    assert_eq!(
        text_of(&gui, "code:sync_transform"),
        "sync_transform - reads Position, writes Transform"
    );
    assert!(!has_node(&gui, "code:lifetime"));
    assert_eq!(
        text_of(&gui, "code_near:lifetime"),
        "lifetime - needs Lifetime"
    );
    assert!(has_node(&gui, "code_header"));
}

#[test]
fn the_code_section_follows_component_changes() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui_for(&fx);
    gui.select(2);
    assert!(!has_node(&gui, "code:movement"));
    assert_eq!(
        text_of(&gui, "code_near:movement"),
        "movement - needs Velocity"
    );
    gui.state_mut().add_component(2, "Velocity").unwrap();
    gui.rebuild();
    assert!(has_node(&gui, "code:movement"));
    assert!(!has_node(&gui, "code_near:movement"));
    let _ = (m, size);
}

#[test]
fn a_component_no_system_uses_gets_a_hint() {
    let fx = Fixture::sandbox();
    let state = fx.open().with_module_schema(schema(
        r#"{"components":[{"name":"Note","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],"systems":[]}"#,
    ));
    let mut gui = EditorGui::new(state);
    gui.state_mut().add_component(0, "Note").unwrap();
    gui.select(0);
    assert_eq!(
        text_of(&gui, "unused:Note"),
        "no system uses this component"
    );
    assert!(!has_node(&gui, "unused:Transform"));
}

#[test]
fn without_a_schema_the_code_section_asks_for_a_reload() {
    let fx = Fixture::sandbox();
    let mut gui = EditorGui::new(fx.open());
    gui.select(0);
    assert!(text_of(&gui, "code_status").contains("Reload code"));
    assert!(!has_node(&gui, "code:movement"));
}

#[test]
fn a_load_error_shows_in_the_code_section_and_the_status_bar() {
    let fx = Fixture::sandbox();
    let mut state = fx
        .open()
        .with_module_override(fx.root().join("missing.wasm"));
    state.reload_module();
    let mut gui = EditorGui::new(state);
    gui.select(0);
    assert!(text_of(&gui, "code_status").contains("missing.wasm"));
    assert!(text_of(&gui, "status").contains("Code: "));
}

#[test]
fn the_remove_button_removes_the_component() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui_for(&fx);
    gui.select(0);
    let rect = gui
        .rect_of("component_remove:Velocity", size, &m)
        .expect("remove button");
    gui.click_at(rect.center(), size, &m);
    assert!(!has(gui.state(), 0, "Velocity"));
    assert!(!has_node(&gui, "component:Velocity"));
    assert!(!has_node(&gui, "code:movement"));
    assert!(gui.state().is_dirty());
}

#[test]
fn the_add_component_dropdown_adds_the_chosen_component() {
    let fx = Fixture::sandbox();
    let (mut gui, m, size) = gui_for(&fx);
    gui.select(2);
    assert!(has_node(&gui, "add_component"));
    choose(&mut gui, "add_component", 0, size, &m); // Velocity
    assert!(has(gui.state(), 2, "Velocity"));
    assert!(has_node(&gui, "component:Velocity"));
    assert!(has_node(&gui, "code:movement"));
    // The dropdown starts again and offers what is still missing.
    assert_eq!(gui.state().addable_components(2), ["Lifetime"]);
}

#[test]
fn nothing_can_be_added_when_the_entity_has_every_component() {
    let fx = Fixture::sandbox();
    let (mut gui, _, _) = gui_for(&fx);
    gui.select(1); // Drifter has everything.
    assert!(!has_node(&gui, "add_component"));
}

#[test]
fn the_reload_button_reports_through_the_status_bar() {
    let fx = Fixture::sandbox();
    let mut gui = EditorGui::new(
        fx.open()
            .with_module_override(fx.root().join("missing.wasm")),
    );
    let (m, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    let rect = gui.rect_of("reload_code", size, &m).expect("reload button");
    gui.click_at(rect.center(), size, &m);
    assert!(text_of(&gui, "status").contains("Code: "));
}

#[test]
fn the_inspector_while_playing_has_no_edit_controls() {
    let dir = tempfile::tempdir().unwrap();
    Project::create(&dir.path().join("game"), "toy").unwrap();
    std::fs::write(
        dir.path().join("game/scenes/main.scene"),
        r#"Scene(entities: [SceneEntity(id: 1, components: {
  "Name": ("A"),
}, dynamic: {"Counter": {"v": 0.0}})])"#,
    )
    .unwrap();
    let module = dir.path().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let mut state = EditorState::open(Project::open(&dir.path().join("game")).unwrap())
        .unwrap()
        .with_module_override(&module);
    state.reload_module();
    let mut gui = EditorGui::new(state);
    gui.select(0);
    assert!(has_node(&gui, "component_remove:Counter"));
    assert!(has_node(&gui, "add_component"));
    assert_eq!(
        text_of(&gui, "code:inc"),
        "inc - reads Counter, writes Counter"
    );

    gui.state_mut().play();
    assert_eq!(
        gui.state().play_state(),
        PlayState::Playing,
        "{}",
        gui.state().status()
    );
    gui.rebuild();
    assert!(!has_node(&gui, "component_remove:Counter"));
    assert!(!has_node(&gui, "add_component"));
    assert!(
        has_node(&gui, "code:inc"),
        "the Code section stays visible while playing"
    );
}

// ---------------------------------------- systems with several queries (E-6, E-7)

/// Askr's shape: a `player` query on the marker `Player`, a `hunters` query
/// that skips `Dead`, and a query of components only one entity has.
const QUERIES_SCHEMA: &str = r#"{
  "components": [
    {"name":"Player","fields":[],"default":{}},
    {"name":"Target","fields":[{"name":"who","type":"entity"}],"default":{"who":null}},
    {"name":"Dead","fields":[],"default":{}},
    {"name":"Run","fields":[{"name":"level","type":"u32"}],"default":{"level":0}},
    {"name":"Unused","fields":[],"default":{}}
  ],
  "systems": [
    {"id":0,"name":"chase","queries":[
      {"name":"player","with":["Player"],"reads":["Transform"]},
      {"name":"hunters","reads":["Target"],"writes":["Transform"],"without":["Dead"]}
    ]},
    {"id":1,"name":"levels","queries":[{"name":"run","writes":["Run"]}]}
  ]
}"#;

#[test]
fn a_system_with_queries_runs_on_entities_one_of_its_queries_matches() {
    let schema = schema(QUERIES_SCHEMA);
    let found = systems_for_entity(&schema, &["Transform", "Player"]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].name, "chase");
    assert_eq!(found[0].query.as_deref(), Some("player"));
    assert_eq!(
        describe_system(&found[0]),
        "chase (player) - reads Transform, with Player"
    );
    let hunter = systems_for_entity(&schema, &["Transform", "Target"]);
    assert_eq!(hunter.len(), 1);
    assert_eq!(hunter[0].query.as_deref(), Some("hunters"));
    assert_eq!(
        describe_system(&hunter[0]),
        "chase (hunters) - reads Target, writes Transform"
    );
    let names = |comps: &[&str]| -> Vec<String> {
        systems_for_entity(&schema, comps)
            .into_iter()
            .map(|m| m.name)
            .collect()
    };
    // `without` keeps the dead out; a module component alone is no query's match.
    assert!(names(&["Transform", "Target", "Dead"]).is_empty());
    assert!(names(&["Transform", "Dead"]).is_empty());
    assert_eq!(names(&["Run"]), ["levels"]);
}

#[test]
fn a_system_with_queries_is_near_when_one_query_lacks_one_component() {
    let schema = schema(QUERIES_SCHEMA);
    let near = systems_needing_one(&schema, &["Player"]);
    assert_eq!(near.len(), 2, "{near:?}");
    assert_eq!(near[0].name, "chase");
    assert_eq!(near[0].query.as_deref(), Some("player"));
    assert_eq!(near[0].missing, ["Transform"]);
    assert_eq!(near[1].name, "levels");
    assert_eq!(near[1].missing, ["Run"]);
}

#[test]
fn components_named_only_in_queries_are_used() {
    let schema = schema(QUERIES_SCHEMA);
    for used in ["Player", "Target", "Run", "Dead"] {
        assert!(component_is_used(&schema, used), "{used}");
    }
    assert!(!component_is_used(&schema, "Unused"));
}
