//! The Project panel: every scene, UI file, image and mod of the project can be
//! opened and looked at, not only the start scene. The project here is laid out
//! like Askr: a menu scene with `Ui` components, a run scene with a 3DS variant,
//! `.ui` files for the desktop and for the two screens of a 3DS.

use std::path::Path;

use ymer_editor::gui::{EditorGui, EditorState, InspectorRow, PlayState, Preview, render_gui};
use ymer_editor::project::Project;
use ymer_script::Description;
use ymer_ui::{MonospaceMetrics, Vec2};

mod common;

const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

const MENU: &str = r##"Scene(entities: [
  SceneEntity(id: 1, components: {"Name": ("Main"),
    "Ui": (source: "assets/ui/main.ui", visible: true, layer: 10, anchor: center)}),
  SceneEntity(id: 2, components: {"Name": ("Settings"),
    "Ui": (source: "assets/ui/settings.ui", visible: false, layer: 10, anchor: center)}),
  SceneEntity(id: 3, components: {"Name": ("Module"),
    "Ui": (source: "", visible: false, layer: 10, anchor: center)}),
])"##;

fn run_scene(extra: &str) -> String {
    format!(
        r##"Scene(entities: [
  SceneEntity(id: 1, components: {{"Name": ("Player"),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "Sprite": (texture: "assets/art/a.png", size: (1.0, 1.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0))}},
    dynamic: {{"Bag": {{"slots": [0,0,0,0,0,0,0,0,0,0,0,0]}}}}),{extra}
])"##
    )
}

const MAIN_UI: &str = r##"(version: 1, nodes: [
  (kind: "column", id: "menu", anchor: "center", size: [200, 100], background: "#ff0000", children: [
    (kind: "label", text: "Askr"),
    (kind: "button", id: "play", text: "Spela", size: [100, 40], background: "#00ff00"),
  ]),
])"##;

const SETTINGS_UI: &str = r##"(nodes: [
  (kind: "panel", id: "all", size: ["fill", "fill"], background: "#0000ff"),
])"##;

/// Upper screen green in the middle, lower screen filled with an image.
const MAIN_3DS_UI: &str = r##"(nodes: [
  (kind: "panel", id: "top", size: [800, 480], background: "#00ff00"),
  (kind: "image", id: "bottom", screen: 1, image: "assets/art/a.png", size: [640, 480]),
])"##;

fn png(path: &Path, color: [u8; 4], size: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(size, size, image::Rgba(color))
        .save(path)
        .unwrap();
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "project.ymer",
        r#"Project(format: 1, name: "Like Askr", ymer_version: "0.1.0",
          start_scene: "scenes/menu.scene", scenes_dir: "scenes", textures_dir: "assets",
          prefabs_dir: "prefabs", game: Some(Game(module: "module/build/m.wasm")))"#,
    );
    write(root, "scenes/menu.scene", MENU);
    write(root, "scenes/run.scene", &run_scene(""));
    write(root, "scenes/platform/3ds/run.scene", &run_scene(""));
    write(root, "assets/ui/main.ui", MAIN_UI);
    write(root, "assets/ui/settings.ui", SETTINGS_UI);
    write(root, "assets/platform/3ds/ui/main.ui", MAIN_3DS_UI);
    write(
        root,
        "assets/ui/broken.ui",
        r#"(nodes: [(kind: "slider")])"#,
    );
    png(&root.join("assets/art/a.png"), [255, 0, 0, 255], 64);
    png(
        &root.join("assets/platform/3ds/art/a.png"),
        [0, 0, 255, 255],
        20,
    );
    // Build output beside the assets is not part of the game.
    png(&root.join("target/x.png"), [9, 9, 9, 255], 1);
    write(
        root,
        "mods/slimes/mod.json",
        r#"{"id":"slimes","version":"1.2.0","api":1,"name":"Slimes"}"#,
    );
    write(root, "mods/slimes/monsters.json", "[]");
    dir
}

fn open(dir: &tempfile::TempDir) -> EditorState {
    EditorState::open(Project::open(dir.path()).unwrap()).unwrap()
}

fn click(gui: &mut EditorGui, id: &str) {
    let m = MonospaceMetrics::default();
    let r = gui
        .rect_of(id, SIZE, &m)
        .unwrap_or_else(|| panic!("no {id}"));
    gui.click_at(r.center(), SIZE, &m);
}

fn has(gui: &EditorGui, id: &str) -> bool {
    gui.document().find(id).is_some()
}

fn labels(state: &EditorState) -> Vec<String> {
    state.entities().iter().map(|e| e.label()).collect()
}

/// The pixel in the middle of a viewport image, relative position 0..1.
fn at(image: &image::RgbaImage, x: f32, y: f32) -> [u8; 3] {
    let p = image.get_pixel(
        (image.width() as f32 * x) as u32,
        (image.height() as f32 * y) as u32,
    );
    [p[0], p[1], p[2]]
}

#[test]
fn lists_every_scene_ui_file_image_and_mod() {
    let dir = project();
    let state = open(&dir);
    let files = state.files();
    assert_eq!(
        files.scenes,
        [
            "scenes/menu.scene",
            "scenes/platform/3ds/run.scene",
            "scenes/run.scene"
        ]
    );
    assert_eq!(
        files.uis,
        [
            "assets/platform/3ds/ui/main.ui",
            "assets/ui/broken.ui",
            "assets/ui/main.ui",
            "assets/ui/settings.ui"
        ]
    );
    assert_eq!(
        files.images,
        ["assets/art/a.png", "assets/platform/3ds/art/a.png"]
    );
    assert_eq!(files.mods.len(), 1);
    assert_eq!(files.mods[0].id, "slimes");
    assert!(files.mods[0].about.contains("1.2.0"));
    assert!(files.mods[0].about.contains("data only"));
}

#[test]
fn a_click_in_the_project_panel_opens_another_scene_and_save_writes_that_file() {
    let dir = project();
    let mut gui = EditorGui::new(open(&dir));
    assert_eq!(gui.state().scene_path(), "scenes/menu.scene");
    click(&mut gui, "scene:scenes/run.scene");
    assert_eq!(gui.state().scene_path(), "scenes/run.scene");
    assert_eq!(labels(gui.state()), ["Player"]);

    let menu = std::fs::read_to_string(dir.path().join("scenes/menu.scene")).unwrap();
    let state = gui.state_mut();
    state.set_field(0, "Name", "value", "Hero").unwrap();
    state.save().unwrap();
    let run = std::fs::read_to_string(dir.path().join("scenes/run.scene")).unwrap();
    assert!(run.contains("Hero"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("scenes/menu.scene")).unwrap(),
        menu
    );
}

#[test]
fn unsaved_changes_keep_the_scene_open() {
    let dir = project();
    let mut state = open(&dir);
    state.add_entity().unwrap();
    let err = state.open_scene("scenes/run.scene").unwrap_err();
    assert!(err.contains("unsaved"), "{err}");
    assert_eq!(state.scene_path(), "scenes/menu.scene");
    assert_eq!(state.entities().len(), 4);
    // Undone, nothing is lost by switching, and the history starts afresh.
    assert!(state.undo());
    state.open_scene("scenes/run.scene").unwrap();
    assert!(!state.can_undo() && !state.can_redo() && !state.is_dirty());
    // A scene that cannot be read leaves the open one alone.
    assert!(state.open_scene("scenes/none.scene").is_err());
    assert_eq!(state.scene_path(), "scenes/run.scene");
}

#[test]
fn play_starts_the_start_scene_whatever_scene_is_open() {
    let dir = project();
    let wasm = dir.path().join("m.wat");
    std::fs::write(
        &wasm,
        common::module_wat(
            r#"{"components":[{"name":"Bag","fields":[{"name":"slots","type":"i32x12"}],"default":{"slots":[0,0,0,0,0,0,0,0,0,0,0,0]}}],"systems":[]}"#,
        ),
    )
    .unwrap();
    let mut state = open(&dir).with_module_override(&wasm);
    state.open_scene("scenes/run.scene").unwrap();
    state.select(0);
    state.play();
    assert_eq!(state.play_state(), PlayState::Playing, "{}", state.status());
    let names: Vec<String> = state.live_list().rows.iter().map(|r| r.label()).collect();
    assert_eq!(names, ["Main", "Settings", "Module"]);
    // The run scene's selection is not some entity of the menu.
    assert_eq!(state.live_selected(), None);
    assert!(state.open_scene("scenes/menu.scene").is_err());
    assert!(state.open_ui("assets/ui/main.ui").is_err());
}

#[test]
fn a_ui_file_shows_its_picture_nodes_and_fields() {
    let dir = project();
    let mut gui = EditorGui::new(open(&dir));
    click(&mut gui, "ui:assets/ui/main.ui");
    let Some(Preview::Ui(ui)) = gui.state().preview() else {
        panic!("no preview: {}", gui.state().status());
    };
    let nodes: Vec<(usize, String)> = ui.nodes.iter().map(|n| (n.depth, n.label())).collect();
    assert_eq!(
        nodes,
        [
            (0, "column  menu".to_string()),
            (1, "label  \"Askr\"".to_string()),
            (1, "button  play".to_string()),
        ]
    );
    let picture = gui.state_mut().render_viewport(640, 400).unwrap();
    // The column is centred in the 1280x720 window: red, with the button in green.
    assert_eq!(at(&picture, 0.5, 0.57), [255, 0, 0]);
    let green = picture.pixels().filter(|p| p.0 == [0, 255, 0, 255]).count();
    assert!(green > 200, "{green}");

    // The node list selects, the inspector shows the fields as written.
    click(&mut gui, "ui_node:2");
    assert!(has(&gui, "field:button.text"));
    assert!(has(&gui, "field:button.size"));
    // The selection frame is around the button.
    let frame = gui.state_mut().selection_outline(640, 400).unwrap();
    let (w, h) = (frame[1].0 - frame[0].0, frame[2].1 - frame[1].1);
    assert!((w / h - 100.0 / 40.0).abs() < 0.1, "{w} x {h}");
    // Clicking the picture selects the topmost node there.
    let m = MonospaceMetrics::default();
    let view = gui.rect_of("viewport_view", SIZE, &m).unwrap();
    gui.click_at(view.center() + Vec2::new(40.0, 20.0), SIZE, &m);
    let Some(Preview::Ui(ui)) = gui.state().preview() else {
        panic!("the preview closed")
    };
    assert_eq!(ui.selected, Some(0));

    // Delete does not reach the scene behind the preview.
    gui.press_key(ymer_ui::Key::Delete, SIZE, &m);
    assert_eq!(gui.state().entities().len(), 3);
    click(&mut gui, "preview_close");
    assert!(gui.state().preview().is_none());
    assert!(has(&gui, "entity:0"));
}

#[test]
fn a_3ds_ui_file_shows_both_screens_with_the_platforms_images() {
    let dir = project();
    let mut state = open(&dir);
    state.open_ui("assets/platform/3ds/ui/main.ui").unwrap();
    let picture = state.render_viewport(600, 600).unwrap();
    assert_eq!(at(&picture, 0.5, 0.25), [0, 255, 0], "the upper screen");
    assert_eq!(
        at(&picture, 0.5, 0.75),
        [0, 0, 255],
        "the lower screen, with the 3DS image and not the desktop's"
    );
    // The lower screen is narrower than the upper one.
    assert_eq!(at(&picture, 0.15, 0.25), [0, 255, 0]);
    assert_ne!(at(&picture, 0.15, 0.75), [0, 0, 255]);
}

#[test]
fn a_ui_file_that_does_not_parse_is_an_error_in_the_status_bar() {
    let dir = project();
    let mut state = open(&dir);
    let err = state.open_ui("assets/ui/broken.ui").unwrap_err();
    assert!(err.contains("slider"), "{err}");
    assert!(state.status().contains("slider"));
    assert!(state.preview().is_none());
}

#[test]
fn a_scene_with_ui_components_shows_the_screens() {
    let dir = project();
    let mut state = open(&dir);
    let picture = state.render_viewport(640, 360).unwrap();
    assert_eq!(at(&picture, 0.5, 0.57), [255, 0, 0], "the visible screen");
    assert_ne!(at(&picture, 0.1, 0.1), [0, 0, 255], "the hidden one is not");
    // Selecting a hidden screen shows that one alone.
    state.select(1);
    let picture = state.render_viewport(640, 360).unwrap();
    assert_eq!(at(&picture, 0.5, 0.57), [0, 0, 255]);
}

#[test]
fn the_3ds_scene_is_drawn_with_the_3ds_images() {
    let dir = project();
    let mut state = open(&dir);
    state.open_scene("scenes/run.scene").unwrap();
    let picture = state.render_viewport(200, 200).unwrap();
    assert_eq!(at(&picture, 0.5, 0.5), [255, 0, 0]);
    state.open_scene("scenes/platform/3ds/run.scene").unwrap();
    let picture = state.render_viewport(200, 200).unwrap();
    assert_eq!(at(&picture, 0.5, 0.5), [0, 0, 255]);
}

#[test]
fn an_image_is_shown_with_its_size() {
    let dir = project();
    let mut gui = EditorGui::new(open(&dir));
    gui.state_mut()
        .open_image("assets/platform/3ds/art/a.png")
        .unwrap();
    assert!(gui.state().view_tag().contains("20 x 20"));
    let picture = gui.state_mut().render_viewport(300, 200).unwrap();
    assert_eq!(at(&picture, 0.5, 0.5), [0, 0, 255]);
    let (mut gui, _) = render_gui(gui, 1280, 720).unwrap();
    assert!(gui.state_mut().open_image("assets/none.png").is_err());
}

#[test]
fn a_tile_layer_is_fitted_and_picked() {
    let dir = project();
    let layer = r#"
  SceneEntity(id: 2, components: {"Name": ("Floor"),
    "Transform": (translation: (0.0, 0.0, -1.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    "TileLayer": (columns: 21, rows: 13, textures: ["assets/art/a.png"], cells: [1])}),"#;
    write(dir.path(), "scenes/run.scene", &run_scene(layer));
    let mut state = open(&dir);
    state.open_scene("scenes/run.scene").unwrap();
    // The first cell is the top left corner of the 21 x 13 layer: in view.
    let picture = state.render_viewport(630, 390).unwrap();
    let red = picture.pixels().filter(|p| p.0 == [255, 0, 0, 255]).count();
    assert!(red > 2 * 15 * 15, "the player and the cell: {red}");
    assert_eq!(state.pick_at(200.0, 195.0, 630, 390), Some(1));
    assert_eq!(state.pick_at(315.0, 195.0, 630, 390), Some(0));
    state.select(1);
    assert!(state.selection_outline(630, 390).is_some());
}

#[test]
fn enum_values_are_readable_in_the_inspector() {
    let dir = project();
    let mut state = open(&dir);
    state.select(0);
    assert!(
        state.scene_rows().contains(&InspectorRow::Field {
            name: "anchor".into(),
            value: "center".into()
        }),
        "{:?}",
        state.scene_rows()
    );
}

#[test]
fn a_long_list_field_wraps_so_its_numbers_can_be_read() {
    let dir = project();
    let mut gui = EditorGui::new(open(&dir));
    gui.state_mut().open_scene("scenes/run.scene").unwrap();
    gui.select(0);
    let m = MonospaceMetrics::default();
    for i in 0..12 {
        let r = gui
            .rect_of(&format!("edit:Bag.slots.{i}"), SIZE, &m)
            .unwrap();
        assert!(r.width >= 30.0, "slot {i} is {} wide", r.width);
        assert!(r.right() <= SIZE.x);
    }
}

#[test]
fn with_nothing_selected_the_inspector_lists_the_game_module() {
    let dir = project();
    let schema = Description::from_json(
        br#"{"components":[{"name":"Bag","fields":[{"name":"slots","type":"i32x12"}],"default":{"slots":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
        "systems":[{"id":0,"name":"bag","reads":["Bag"],"writes":[]}]}"#,
    )
    .unwrap();
    let gui = EditorGui::new(open(&dir).with_module_schema(schema));
    assert!(has(&gui, "module_component:Bag"));
    assert!(has(&gui, "code:bag"));
}

#[test]
fn a_mod_row_tells_what_the_mod_is() {
    let dir = project();
    let mut gui = EditorGui::new(open(&dir));
    click(&mut gui, "mod:slimes");
    assert!(
        gui.state().status().contains("Slimes 1.2.0"),
        "{}",
        gui.state().status()
    );
}

/// `screen: 1` means the second screen where there is one; in a desktop window the
/// node is drawn with the others (E-35).
#[test]
fn a_desktop_ui_file_with_screen_1_nodes_is_shown_in_the_window() {
    let dir = project();
    write(
        dir.path(),
        "assets/ui/main.ui",
        r##"(nodes: [(kind: "panel", screen: 1, anchor: "center", size: [600, 300], background: "#ff0000")])"##,
    );
    let mut state = open(&dir);
    for preview in [false, true] {
        if preview {
            state.open_ui("assets/ui/main.ui").unwrap();
            assert!(
                state.view_tag().contains("1280 x 720"),
                "{}",
                state.view_tag()
            );
        }
        let picture = state.render_viewport(640, 400).unwrap();
        assert_eq!(at(&picture, 0.5, 0.5), [255, 0, 0], "preview: {preview}");
    }
}

#[test]
fn a_system_registered_with_queries_opens_its_source() {
    let dir = project();
    write(dir.path(), "module/Cargo.toml", "[package]\nname = \"m\"\n");
    write(
        dir.path(),
        "module/src/lib.rs",
        "fn init(m: &mut ModuleBuilder) {\n    m.system_queries(\n        SYS_HUD,\n        \"hud\",\n        &[],\n    );\n}\n",
    );
    let gui = EditorGui::new(open(&dir));
    assert_eq!(
        gui.code().find_system("hud"),
        Some(("src/lib.rs".to_string(), 4, 9))
    );
}
