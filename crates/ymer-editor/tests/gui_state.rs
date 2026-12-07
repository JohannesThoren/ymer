use std::path::PathBuf;

use ymer_editor::gui::{EditorGui, EditorState, InspectorRow, PlayState};
use ymer_editor::project::Project;
use ymer_ui::{MonospaceMetrics, Vec2};

fn sandbox() -> EditorState {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/sandbox");
    EditorState::open(Project::open(&root).unwrap()).unwrap()
}

fn field(name: &str, value: &str) -> InspectorRow {
    InspectorRow::Field {
        name: name.into(),
        value: value.into(),
    }
}

fn component(name: &str, dynamic: bool) -> InspectorRow {
    InspectorRow::Component {
        name: name.into(),
        dynamic,
    }
}

#[test]
fn lists_the_entities_of_the_start_scene() {
    let state = sandbox();
    let labels: Vec<String> = state.entities().iter().map(|e| e.label()).collect();
    assert_eq!(labels, ["Walker", "Drifter", "Marker", "Timer"]);
    assert_eq!(state.entities()[1].id, 2);
    assert_eq!(state.selected(), None);
    assert!(state.inspector_rows().is_empty());
    assert_eq!(state.play_state(), PlayState::Stopped);
}

#[test]
fn select_changes_selection_and_ignores_out_of_range() {
    let mut state = sandbox();
    state.select(2);
    assert_eq!(state.selected(), Some(2));
    state.select(99);
    assert_eq!(state.selected(), Some(2));
}

/// The rows of the module's components only (the sandbox entities also carry
/// engine components, which come first).
fn dynamic_rows(state: &EditorState) -> Vec<InspectorRow> {
    let rows = state.inspector_rows();
    let first = rows
        .iter()
        .position(|r| matches!(r, InspectorRow::Component { dynamic: true, .. }))
        .expect("a module component");
    rows[first..].to_vec()
}

#[test]
fn inspector_shows_dynamic_components_with_exact_values() {
    let mut state = sandbox();
    state.select(1);
    assert_eq!(
        dynamic_rows(&state),
        vec![
            component("Lifetime", true),
            field("seconds", "3.0"),
            component("Position", true),
            field("pos", "[0.0, 2.0, 0.0]"),
            component("Velocity", true),
            field("vel", "[0.0, -0.5, 0.25]"),
        ]
    );
    state.select(2);
    assert_eq!(
        dynamic_rows(&state),
        vec![
            component("Position", true),
            field("pos", "[-4.0, 1.0, 2.0]")
        ]
    );
}

#[test]
fn sandbox_entities_carry_engine_components_before_the_module_ones() {
    let mut state = sandbox();
    state.select(0);
    let engine: Vec<String> = state
        .inspector_rows()
        .into_iter()
        .filter_map(|r| match r {
            InspectorRow::Component {
                name,
                dynamic: false,
            } => Some(name),
            _ => None,
        })
        .collect();
    assert_eq!(engine, ["Name", "Sprite", "Transform"]);
}

#[test]
fn builtin_components_come_first_and_names_are_used() {
    let dir = tempfile::tempdir().unwrap();
    let project = Project::create(dir.path(), "named").unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    std::fs::write(
        dir.path().join("scenes/main.scene"),
        r#"Scene(entities: [SceneEntity(id: 7, components: {"Name": ("Player")}, dynamic: {"Hp": {"v": 5}}), SceneEntity(id: 8, components: {}, dynamic: {})])"#,
    )
    .unwrap();
    let mut state = EditorState::open(project).unwrap();
    assert_eq!(state.entities()[0].label(), "Player");
    assert_eq!(state.entities()[1].label(), "Entity 1");
    state.select(0);
    assert_eq!(
        state.inspector_rows(),
        vec![
            component("Name", false),
            field("value", "\"Player\""),
            component("Hp", true),
            field("v", "5"),
        ]
    );
}

#[test]
fn clicking_a_hierarchy_row_selects_it() {
    let mut gui = EditorGui::new(sandbox());
    let metrics = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    let row = gui
        .rect_of("entity:2", size, &metrics)
        .expect("row 2 exists");
    gui.click_at(row.center(), size, &metrics);
    assert_eq!(gui.state().selected(), Some(2));
    // The inspector in the rebuilt document now lists that entity.
    assert!(gui.document().find("field:Position.pos").is_some());
    let row = gui.rect_of("entity:0", size, &metrics).unwrap();
    gui.click_at(row.center(), size, &metrics);
    assert_eq!(gui.state().selected(), Some(0));
}

#[test]
fn clicking_empty_space_keeps_selection() {
    let mut gui = EditorGui::new(sandbox());
    let metrics = MonospaceMetrics::default();
    let size = Vec2::new(1280.0, 720.0);
    gui.select(1);
    gui.click_at(Vec2::new(640.0, 20.0), size, &metrics); // the top bar; empty viewport space deselects now
    assert_eq!(gui.state().selected(), Some(1));
}
