//! Mods with code in the editor: loading each mod's module description, errors,
//! the Code section, and adding, removing and editing `<mod-id>/<Name>` components.
//! Fixtures are WAT modules in a tempdir copy of the sandbox project; no cargo.

mod common;

use std::path::{Path, PathBuf};

use common::{counter_module, module_wat};
use ymer_editor::gui::{EditorGui, EditorState, InspectorRow, SystemMatch, describe_system};
use ymer_editor::project::Project;
use ymer_script::Description;

const SANDBOX_SCHEMA: &str = r#"{
  "components": [
    {"name":"Position","fields":[{"name":"pos","type":"f32x3"}],"default":{"pos":[0.0,0.0,0.0]},"public":true},
    {"name":"Velocity","fields":[{"name":"vel","type":"f32x3"}],"default":{"vel":[0.0,0.0,0.0]}}
  ],
  "systems": [
    {"id":0,"name":"movement","reads":["Velocity"],"writes":["Position"]},
    {"id":2,"name":"sync_transform","reads":["Position"],"writes":["Transform"]}
  ]
}"#;

/// Mod `bob-mod`: components Phase and Stats, the game's Position as `game:Position`.
const BOB_MOD: &str = r#"{
  "components": [
    {"name":"Phase","fields":[{"name":"t","type":"f32"}],"default":{"t":0.5}},
    {"name":"Stats","fields":[{"name":"count","type":"u32"},{"name":"cell","type":"u32x2"}],
     "default":{"count":0,"cell":[0,0]}},
    {"name":"Unused","fields":[{"name":"x","type":"f32"}],"default":{"x":1.0}},
    {"name":"game:Position","fields":[{"name":"pos","type":"f32x3"}],"default":{"pos":[0.0,0.0,0.0]}}
  ],
  "systems": [
    {"id":0,"name":"bob","reads":["Phase","game:Position"],"writes":["Transform"]},
    {"id":1,"name":"count","reads":["Stats"],"writes":["Stats"]},
    {"id":2,"name":"idle","reads":[],"writes":[]}
  ]
}"#;

const OTHER_MOD: &str = r#"{
  "components": [{"name":"Phase","fields":[{"name":"t","type":"f32"}],"default":{"t":9.0}}],
  "systems": [{"id":0,"name":"spin","reads":["Phase"],"writes":["Phase"]}]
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

    /// `mods/<folder>/` with a manifest for `id` and the module described by `json`.
    fn add_mod(&self, folder: &str, id: &str, json: &str) {
        let dir = self.root().join("mods").join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mod.json"),
            format!(
                r#"{{"id":"{id}","version":"0.1.0","api":1,"name":"{id}","module":"code/mod.wasm"}}"#
            ),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("code")).unwrap();
        std::fs::write(dir.join("code/mod.wasm"), module_wat(json)).unwrap();
    }

    fn open(&self) -> EditorState {
        EditorState::open(Project::open(self.root()).unwrap()).unwrap()
    }

    /// Sandbox with the sandbox schema injected and `bob-mod` loaded by a reload.
    fn state(&self) -> EditorState {
        let mut state = self.open().with_module_schema(schema(SANDBOX_SCHEMA));
        state.reload_mods();
        state
    }

    fn with_bob(&self) -> EditorState {
        self.add_mod("bob", "bob-mod", BOB_MOD);
        self.state()
    }
}

fn has(state: &EditorState, index: usize, name: &str) -> bool {
    state
        .entity_component_names(index)
        .iter()
        .any(|n| n == name)
}

fn lines(systems: &[SystemMatch]) -> Vec<String> {
    systems.iter().map(describe_system).collect()
}

fn field(state: &EditorState, name: &str) -> String {
    state
        .scene_rows()
        .into_iter()
        .find_map(|r| match r {
            InspectorRow::Field { name: n, value } if n == name => Some(value),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no field {name}"))
}

// ---------------------------------------------------------------- loading

#[test]
fn reload_module_loads_the_description_of_each_mod_with_a_module() {
    let fx = Fixture::sandbox();
    fx.add_mod("bob", "bob-mod", BOB_MOD);
    fx.add_mod("zed-folder", "aaa", OTHER_MOD);
    // A data-only mod has no module and is not listed.
    let data = fx.root().join("mods/data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("mod.json"),
        r#"{"id":"data","version":"1","api":1,"name":"Data"}"#,
    )
    .unwrap();
    // Neither are loose files nor folders without a mod.json.
    std::fs::write(fx.root().join("mods/notes.txt"), "x").unwrap();
    std::fs::create_dir_all(fx.root().join("mods/empty")).unwrap();

    let module = fx.root().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let mut state = fx.open().with_module_override(&module);
    assert!(state.mod_schemas().is_empty(), "nothing before a reload");
    state.reload_module();

    let ids: Vec<&String> = state.mod_schemas().keys().collect();
    assert_eq!(
        ids,
        ["aaa", "bob-mod"],
        "keyed by the manifest id, in id order"
    );
    let bob = state.mod_schemas()["bob-mod"].as_ref().unwrap();
    assert_eq!(bob.components[0].name, "Phase");
    assert_eq!(bob.systems[0].name, "bob");
    assert!(state.module_schema().is_some(), "the game still loads");
    assert!(state.status().contains("Code loaded"), "{}", state.status());
}

#[test]
fn a_project_without_mods_has_no_mod_schemas() {
    let fx = Fixture::sandbox();
    let module = fx.root().join("counter.wat");
    std::fs::write(&module, counter_module()).unwrap();
    let mut state = fx.open().with_module_override(&module);
    state.reload_module();
    assert!(state.mod_schemas().is_empty());
    assert!(state.mod_errors().is_empty());
}

#[test]
fn a_pak_in_mods_loads_too() {
    let fx = Fixture::sandbox();
    fx.add_mod("bob", "bob-mod", BOB_MOD);
    let pack = ymer_mod::ModPack::from_dir(&fx.root().join("mods/bob")).unwrap();
    std::fs::remove_dir_all(fx.root().join("mods/bob")).unwrap();
    pack.to_pak_file(&fx.root().join("mods/bob-mod.pak"))
        .unwrap();
    let state = fx.state();
    assert!(state.mod_schemas()["bob-mod"].is_ok());
}

#[test]
fn a_mod_that_fails_to_load_shows_its_error_and_never_panics() {
    let fx = Fixture::sandbox();
    fx.add_mod("bob", "bob-mod", BOB_MOD);
    fx.add_mod("bad", "bad", BOB_MOD);
    std::fs::write(fx.root().join("mods/bad/code/mod.wasm"), b"not a module").unwrap();
    // A manifest that cannot be read is reported under its folder name.
    let broken = fx.root().join("mods/broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("mod.json"), "{ nope").unwrap();
    // A corrupt .pak too, under its file name.
    std::fs::write(fx.root().join("mods/corrupt.pak"), b"junk").unwrap();

    let state = fx.state();
    assert!(
        state.mod_schemas()["bob-mod"].is_ok(),
        "the others still load"
    );
    let err = state.mod_schemas()["bad"].as_ref().unwrap_err();
    assert!(!err.is_empty());
    assert!(state.mod_schemas()["broken"].is_err());
    assert!(state.mod_schemas()["corrupt.pak"].is_err());
    let errors = state.mod_errors();
    assert_eq!(errors.len(), 3);
    assert!(errors[0].starts_with("mod bad: "), "{errors:?}");
    let status = state.status();
    assert!(status.contains("mod bad: "), "{status}");
    assert!(status.contains("mod broken: "), "{status}");
    assert!(state.summary().contains("mod bad: "));
}

#[test]
fn a_mod_with_an_invalid_component_name_is_an_error() {
    let fx = Fixture::sandbox();
    fx.add_mod(
        "bad",
        "bad",
        r#"{"components":[{"name":"Bad Name","fields":[],"default":{}}],"systems":[]}"#,
    );
    let state = fx.state();
    let err = state.mod_schemas()["bad"].as_ref().unwrap_err();
    assert!(err.contains("Bad Name"), "{err}");
}

#[test]
fn a_reload_picks_up_a_changed_mod_and_forgets_a_removed_one() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    assert!(state.mod_schemas().contains_key("bob-mod"));
    fx.add_mod("bob", "bob-mod", OTHER_MOD);
    state.reload_mods();
    assert_eq!(
        state.mod_schemas()["bob-mod"].as_ref().unwrap().systems[0].name,
        "spin"
    );
    std::fs::remove_dir_all(fx.root().join("mods")).unwrap();
    state.reload_mods();
    assert!(state.mod_schemas().is_empty());
}

// ------------------------------------------------------------ the systems

#[test]
fn mod_systems_follow_the_games_prefixed_with_the_mod_id() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    // Walker (0): Position, Velocity, Transform. Give it Phase.
    state.add_component(0, "bob-mod/Phase").unwrap();
    let all = state.entity_systems(0);
    assert_eq!(
        lines(&all),
        [
            "movement - reads Velocity, writes Position",
            "sync_transform - reads Position, writes Transform",
            "bob-mod: bob - reads bob-mod/Phase, game:Position, writes Transform",
            // `idle` names no component: it runs on entities with a module component.
            "bob-mod: idle - no components",
        ]
    );
    assert_eq!(all[2].module.as_deref(), Some("bob-mod"));
    assert_eq!(all[0].module, None);
}

#[test]
fn a_game_prefixed_component_means_the_games_component() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    // The Marker (2) has Position but no Phase: `bob` is one component short.
    let near = state.entity_systems_nearly(2);
    let bob = near
        .iter()
        .find(|m| m.name == "bob")
        .expect("bob is nearly");
    assert_eq!(bob.missing, ["bob-mod/Phase"]);
    state.add_component(2, "bob-mod/Phase").unwrap();
    assert!(
        state.entity_systems(2).iter().any(|m| m.name == "bob"),
        "Position on the entity satisfies game:Position"
    );
    // An entity without the game's Position does not match.
    state.remove_component(2, "Position").unwrap();
    assert!(!state.entity_systems(2).iter().any(|m| m.name == "bob"));
}

#[test]
fn a_mods_component_does_not_satisfy_another_mods_system() {
    let fx = Fixture::sandbox();
    fx.add_mod("other", "other", OTHER_MOD);
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    let names = |s: &EditorState| -> Vec<String> {
        s.entity_systems(0)
            .into_iter()
            .map(|m| format!("{:?}:{}", m.module, m.name))
            .collect()
    };
    assert!(names(&state).contains(&"Some(\"bob-mod\"):bob".to_string()));
    assert!(!names(&state).iter().any(|n| n.contains("spin")));
    state.add_component(0, "other/Phase").unwrap();
    assert!(names(&state).contains(&"Some(\"other\"):spin".to_string()));
}

#[test]
fn mod_systems_are_listed_without_the_game_module() {
    let fx = Fixture::sandbox();
    fx.add_mod("bob", "bob-mod", BOB_MOD);
    let mut state = fx.open();
    state.reload_mods();
    assert!(state.module_schema().is_none());
    state.add_component(0, "bob-mod/Stats").unwrap();
    assert_eq!(
        lines(&state.entity_systems(0)),
        [
            "bob-mod: count - reads bob-mod/Stats, writes bob-mod/Stats",
            "bob-mod: idle - no components"
        ]
    );
}

#[test]
fn a_mod_component_no_system_names_is_unused() {
    let fx = Fixture::sandbox();
    let state = fx.with_bob();
    assert!(state.component_is_unused("bob-mod/Unused"));
    assert!(!state.component_is_unused("bob-mod/Phase"));
    assert!(!state.component_is_unused("bob-mod/Ghost"));
    assert!(!state.component_is_unused("Transform"));
}

// -------------------------------------------------- add / remove / edit

#[test]
fn addable_components_include_the_mods_as_mod_id_slash_name() {
    let fx = Fixture::sandbox();
    fx.add_mod("other", "other", OTHER_MOD);
    let state = fx.with_bob();
    // Marker (2) has Position; the game's Velocity comes before the mods', in mod-id order.
    assert_eq!(
        state.addable_components(2),
        [
            "Velocity",
            "bob-mod/Phase",
            "bob-mod/Stats",
            "bob-mod/Unused",
            "other/Phase"
        ]
    );
    // `game:Position` is not a component of the mod's own.
    assert!(
        !state
            .addable_components(2)
            .iter()
            .any(|n| n.contains("game:"))
    );
}

#[test]
fn add_component_uses_the_mod_schema_default_and_is_undoable() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(2, "bob-mod/Phase").unwrap();
    assert!(has(&state, 2, "bob-mod/Phase"));
    assert!(state.is_dirty());
    state.select(2);
    assert_eq!(field(&state, "t"), "0.5");
    assert!(
        !state
            .addable_components(2)
            .contains(&"bob-mod/Phase".to_string())
    );
    assert!(state.status().contains("Added bob-mod/Phase"));

    assert!(state.undo());
    assert!(!has(&state, 2, "bob-mod/Phase"));
    assert!(!state.is_dirty());
    assert!(state.redo());
    assert!(has(&state, 2, "bob-mod/Phase"));

    let err = state.add_component(2, "bob-mod/Phase").unwrap_err();
    assert!(err.contains("already has bob-mod/Phase"), "{err}");
}

#[test]
fn add_component_errors_for_unknown_or_failed_mods() {
    let fx = Fixture::sandbox();
    fx.add_mod("bad", "bad", BOB_MOD);
    std::fs::write(fx.root().join("mods/bad/code/mod.wasm"), b"nope").unwrap();
    let mut state = fx.with_bob();
    let before = state.history_len();
    let err = state.add_component(2, "ghost/Phase").unwrap_err();
    assert!(err.contains("no mod ghost"), "{err}");
    let err = state.add_component(2, "bob-mod/Ghost").unwrap_err();
    assert!(
        err.contains("mod bob-mod has no component named Ghost"),
        "{err}"
    );
    let err = state.add_component(2, "bad/Phase").unwrap_err();
    assert!(err.contains("mod bad"), "{err}");
    assert_eq!(state.history_len(), before);
    assert!(!state.is_dirty());
}

#[test]
fn remove_component_restores_the_values_with_undo() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    state.set_field(0, "bob-mod/Phase", "t", "2.5").unwrap();
    state.remove_component(0, "bob-mod/Phase").unwrap();
    assert!(!has(&state, 0, "bob-mod/Phase"));
    assert!(state.undo());
    state.select(0);
    assert_eq!(field(&state, "t"), "2.5");
    assert!(state.redo());
    assert!(!has(&state, 0, "bob-mod/Phase"));
}

#[test]
fn set_field_validates_against_the_mod_schema() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Stats").unwrap();
    let before = state.history_len();
    for (field, text, expect) in [
        ("count", "-1", "between 0 and 4294967295"),
        ("count", "3.5", "whole number"),
        ("cell.2", "1", "no element 2"),
        ("cell", "1", "expects 2 numbers"),
        ("ghost", "1", "no field ghost"),
    ] {
        let err = state
            .set_field(0, "bob-mod/Stats", field, text)
            .unwrap_err();
        assert!(err.contains(expect), "{field} = {text}: {err}");
    }
    assert_eq!(state.history_len(), before, "failed edits are not recorded");

    state.set_field(0, "bob-mod/Stats", "count", "7").unwrap();
    state.set_field(0, "bob-mod/Stats", "cell", "3, 4").unwrap();
    state.select(0);
    assert_eq!(field(&state, "count"), "7");
    assert_eq!(field(&state, "cell"), "[3, 4]");
    assert!(state.undo());
    assert_eq!(field(&state, "cell"), "[0, 0]");
}

#[test]
fn a_field_missing_from_the_mod_schema_names_the_mod() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    // The scene holds a field the schema does not: the module changed.
    state.set_field(0, "bob-mod/Phase", "t", "1").unwrap();
    fx.add_mod(
        "bob",
        "bob-mod",
        r#"{"components":[{"name":"Phase","fields":[{"name":"u","type":"f32"}],"default":{"u":0.0}}],"systems":[]}"#,
    );
    state.reload_mods();
    let err = state.set_field(0, "bob-mod/Phase", "t", "2").unwrap_err();
    assert!(err.contains("no field t in mod bob-mod"), "{err}");
}

#[test]
fn mod_components_survive_a_save_with_their_namespaced_keys() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(2, "bob-mod/Phase").unwrap();
    state.set_field(2, "bob-mod/Phase", "t", "1.5").unwrap();
    state.add_component(0, "bob-mod/Stats").unwrap();
    state.save().unwrap();
    assert!(!state.is_dirty());

    let text = std::fs::read_to_string(fx.root().join("scenes/main.scene")).unwrap();
    assert!(text.contains("\"bob-mod/Phase\""), "{text}");

    let mut reopened = fx.open();
    assert!(has(&reopened, 2, "bob-mod/Phase"));
    assert!(has(&reopened, 0, "bob-mod/Stats"));
    reopened.select(2);
    assert_eq!(field(&reopened, "t"), "1.5");
}

// -------------------------------------------------------------- the GUI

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

#[test]
fn the_code_section_lists_mod_systems_after_the_games() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    let mut gui = EditorGui::new(state);
    gui.select(0);
    assert_eq!(
        text_of(&gui, "code:movement"),
        "movement - reads Velocity, writes Position"
    );
    assert_eq!(
        text_of(&gui, "modcode:bob-mod:bob"),
        "bob-mod: bob - reads bob-mod/Phase, game:Position, writes Transform"
    );
    assert_eq!(
        text_of(&gui, "modcode_near:bob-mod:count"),
        "bob-mod: count - needs bob-mod/Stats"
    );
}

#[test]
fn a_mod_error_shows_in_the_code_section_and_the_status_bar() {
    let fx = Fixture::sandbox();
    fx.add_mod("bad", "bad", BOB_MOD);
    std::fs::write(fx.root().join("mods/bad/code/mod.wasm"), b"nope").unwrap();
    let mut gui = EditorGui::new(fx.state());
    gui.select(0);
    assert!(text_of(&gui, "mod_error:bad").starts_with("mod bad: "));
    assert!(text_of(&gui, "status").contains("mod bad: "));
}

#[test]
fn the_inspector_tags_mod_components_with_the_mod_id() {
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    let mut gui = EditorGui::new(state);
    gui.select(0);
    assert_eq!(text_of(&gui, "tag:bob-mod/Phase"), "mod bob-mod");
    assert_eq!(text_of(&gui, "tag:Velocity"), "module");
    assert_eq!(text_of(&gui, "tag:Transform"), "engine");
    assert!(has_node(&gui, "component_remove:bob-mod/Phase"));
    assert!(has_node(&gui, "field:bob-mod/Phase.t"));
}

#[test]
fn clicking_a_mod_system_line_shows_its_full_text_in_the_status_bar() {
    use ymer_ui::{MonospaceMetrics, Vec2};
    let fx = Fixture::sandbox();
    let mut state = fx.with_bob();
    state.add_component(0, "bob-mod/Phase").unwrap();
    let mut gui = EditorGui::new(state);
    gui.select(0);
    let (m, size) = (MonospaceMetrics::default(), Vec2::new(1280.0, 720.0));
    let rect = gui
        .rect_of("modcode:bob-mod:bob", size, &m)
        .expect("the line");
    gui.click_at(rect.center(), size, &m);
    assert_eq!(
        gui.state().status(),
        "bob-mod: bob - reads bob-mod/Phase, game:Position, writes Transform"
    );
}
