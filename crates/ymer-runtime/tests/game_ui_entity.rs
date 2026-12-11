//! E-30: the UI tree as an entity. A screen (HUD, bag, shop, menu) is one entity with the engine
//! component `Ui`: its tree comes from a `.ui` file (RON) or, without a file, from the module's
//! `ymer_ui`. `visible`, `layer` and `anchor` decide whether, in which order and where it is
//! drawn. `Ui` is engine component 7 (columns, writes, spawns). WAT modules; no GPU.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, ConsoleLog, LogLevel, Ui, UiAnchor};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::game_ui::{MAX_DEPTH, MAX_NODES, ROOT_ID, parse_ui_file};
use ymer_ui::prelude::*;

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect()
    }
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A guest with one system `sys` (`body` runs per row with `$a` at the row's first column),
/// a command blob `cmds` (count first) after the rows, and, with `ui`, a `ymer_ui` that
/// always returns `ui`.
fn guest(sys: &str, body: &str, cmds: &[u8], ui: Option<&str>) -> Vec<u8> {
    let json = format!(r#"{{"components":[],"systems":[{sys}]}}"#);
    let tail = format!(
        "(memory.copy (i32.add (local.get $out) (local.get $len)) (i32.const 2048) (i32.const {n}))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {n}))))",
        n = cmds.len()
    );
    let ui_export = match ui {
        Some(tree) => format!(
            r#"(data (i32.const 3072) "{t}")
  (func (export "ymer_ui") (param f32 i32 i32) (result i64)
    (i64.or (i64.shl (i64.const 3072) (i64.const 32)) (i64.const {n})))"#,
            t = esc(tree.as_bytes()),
            n = tree.len()
        ),
        None => String::new(),
    };
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{cmds_esc}")
  {ui_export}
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
    (local $out i32) (local $i i32) (local $n i32) (local $a i32) (local $stride i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 1024))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (if (i32.gt_u (local.get $n) (i32.const 0))
      (then (local.set $stride (i32.div_u (i32.sub (local.get $len) (i32.const 4)) (local.get $n)))))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (local.get $stride)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    {tail}))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        cmds_esc = esc(cmds),
    )
    .into_bytes()
}

const NOOP: &str = r#"{"id":0,"name":"noop","reads":[],"writes":[]}"#;
/// An empty command blob.
const NO_CMDS: &[u8] = &[0, 0, 0, 0];

fn runtime(scene: &str, files: &[(&str, &str)], wasm: Vec<u8>) -> GameRuntime {
    let mut map = HashMap::new();
    map.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Ui", module: "game.wasm", start_scene: "s.scene")"#
            .to_vec(),
    );
    map.insert("s.scene".to_string(), scene.as_bytes().to_vec());
    map.insert("game.wasm".to_string(), wasm);
    for (path, text) in files {
        map.insert(path.to_string(), text.as_bytes().to_vec());
    }
    GameRuntime::load(Arc::new(MemSource(map))).unwrap()
}

/// A scene of screen entities, each `(name, Ui RON)`.
fn scene(screens: &[(&str, &str)]) -> String {
    let entities: Vec<String> = screens
        .iter()
        .enumerate()
        .map(|(i, (name, ui))| {
            format!(
                r#"(id: {}, components: {{"Name": ("{name}"), "Ui": {ui}}})"#,
                i + 1
            )
        })
        .collect();
    format!("(entities: [{}])", entities.join(",\n"))
}

/// The ids of the root's children (the screens' top nodes, in drawing order).
fn top_ids(rt: &GameRuntime) -> Vec<String> {
    rt.ui_document()
        .map(|d| d.root.children.iter().map(|n| n.id.clone()).collect())
        .unwrap_or_default()
}

fn ui_entities(rt: &mut GameRuntime) -> Vec<Entity> {
    let mut q = rt.world_mut().query_filtered::<Entity, With<Ui>>();
    q.iter(rt.world()).collect()
}

const HUD_FILE: &str = r##"// The HUD: a health row at the top left, a bag button at the bottom right.
(
    version: 1,
    nodes: [
        (kind: "row", id: "health", anchor: "top_left", offset: [8, 8], gap: 4, children: [
            (kind: "image", id: "heart", image: "ui/heart.png", size: [16, 16]),
            (kind: "label", id: "hp_label", text: "HP", color: "#d8d0c0"),
        ]),
        (kind: "panel", id: "frame", anchor: "bottom_right", padding: 6,
         nine_slice: (image: "ui/frame.png", size: [48, 48], border: 16),
         children: [
            (kind: "column", gap: 2, children: [
                (kind: "button", id: "bag", text: "Bag"),
            ]),
        ]),
    ],
)
"##;

// ------------------------------------------------------------------ the file format

#[test]
fn a_ui_file_is_ron_with_rows_columns_images_nine_slices_text_and_anchors() {
    let root = parse_ui_file(HUD_FILE.as_bytes()).unwrap();
    assert_eq!(root.id, ROOT_ID);
    let doc = Document::new(root);
    let health = doc.find("health").unwrap();
    assert_eq!(health.style.layout, Layout::Row);
    assert_eq!(health.style.anchor, Anchor::TopLeft);
    assert_eq!(health.style.offset, Vec2::new(8.0, 8.0));
    assert!(
        matches!(&doc.find("heart").unwrap().kind, Kind::Image { source } if source == "ui/heart.png")
    );
    assert_eq!(doc.find("hp_label").unwrap().kind.text(), Some("HP"));
    let frame = doc.find("frame").unwrap();
    assert_eq!(frame.style.anchor, Anchor::BottomRight);
    let nine = frame.style.background_image.as_ref().expect("nine-slice");
    assert_eq!(nine.source, "ui/frame.png");
    assert_eq!(frame.children[0].style.layout, Layout::Column);
    assert!(matches!(doc.find("bag").unwrap().kind, Kind::Button { .. }));
}

#[test]
fn a_ui_file_is_checked_against_the_abi_limits_and_names_the_node() {
    // Too many nodes.
    let many: Vec<String> = (0..=MAX_NODES)
        .map(|_| r#"(kind: "spacer")"#.to_string())
        .collect();
    let text = format!("(nodes: [{}])", many.join(","));
    let err = format!("{:#}", parse_ui_file(text.as_bytes()).unwrap_err());
    assert!(err.contains(&MAX_NODES.to_string()), "{err}");

    // Too deep.
    let mut deep = r#"(kind: "spacer")"#.to_string();
    for _ in 0..MAX_DEPTH {
        deep = format!(r#"(kind: "column", children: [{deep}])"#);
    }
    let err = format!(
        "{:#}",
        parse_ui_file(format!("(nodes: [{deep}])").as_bytes()).unwrap_err()
    );
    assert!(err.contains(&MAX_DEPTH.to_string()), "{err}");

    // Unknown field, named with the node's path and id.
    let err = format!(
        "{:#}",
        parse_ui_file(br##"(nodes: [(kind: "row", id: "r", children: [(kind: "label", id: "x", colour: "#fff")])])"##)
            .unwrap_err()
    );
    assert!(err.contains("\"x\"") && err.contains("colour"), "{err}");

    // Not RON at all.
    let err = format!("{:#}", parse_ui_file(b"(nodes: [").unwrap_err());
    assert!(err.contains("RON"), "{err}");
}

// ------------------------------------------------------------------ screens in a scene

#[test]
fn a_screen_in_a_scene_draws_its_file_without_any_module_ui() {
    let mut rt = runtime(
        &scene(&[("Hud", r#"(source: "ui/hud.ui")"#)]),
        &[("ui/hud.ui", HUD_FILE)],
        guest(NOOP, "", NO_CMDS, None),
    );
    rt.step(0.016).unwrap();
    // One entity for the whole tree, however many nodes it has.
    assert_eq!(ui_entities(&mut rt).len(), 1);
    let doc = rt.ui_document().expect("the HUD is drawn");
    assert_eq!(doc.root.id, ROOT_ID);
    assert!(doc.find("hp_label").is_some() && doc.find("bag").is_some());
    assert_eq!(top_ids(&rt), ["health", "frame"]);
}

#[test]
fn hidden_screens_are_not_drawn_and_layers_order_the_rest() {
    let files = [
        (
            "ui/a.ui",
            r#"(nodes: [(kind: "label", id: "a", text: "A")])"#,
        ),
        (
            "ui/b.ui",
            r#"(nodes: [(kind: "label", id: "b", text: "B")])"#,
        ),
        (
            "ui/c.ui",
            r#"(nodes: [(kind: "label", id: "c", text: "C")])"#,
        ),
    ];
    let mut rt = runtime(
        &scene(&[
            ("A", r#"(source: "ui/a.ui", layer: 5)"#),
            ("B", r#"(source: "ui/b.ui", layer: 1)"#),
            ("C", r#"(source: "ui/c.ui", visible: false)"#),
        ]),
        &files,
        guest(NOOP, "", NO_CMDS, None),
    );
    rt.step(0.016).unwrap();
    assert_eq!(top_ids(&rt), ["b", "a"]);

    // Switching a screen on and off is a component write.
    for e in ui_entities(&mut rt) {
        let mut ui = rt.world_mut().get_mut::<Ui>(e).unwrap();
        ui.visible = !ui.visible;
    }
    rt.step(0.016).unwrap();
    assert_eq!(top_ids(&rt), ["c"]);
}

#[test]
fn the_screen_anchor_places_top_nodes_that_set_none() {
    let file = r#"(nodes: [(kind: "panel", id: "bag"), (kind: "label", id: "gold", anchor: "top_right")])"#;
    let mut rt = runtime(
        &scene(&[("Bag", r#"(source: "ui/bag.ui", anchor: center)"#)]),
        &[("ui/bag.ui", file)],
        guest(NOOP, "", NO_CMDS, None),
    );
    rt.step(0.016).unwrap();
    let doc = rt.ui_document().unwrap();
    assert_eq!(doc.find("bag").unwrap().style.anchor, Anchor::Center);
    assert_eq!(doc.find("gold").unwrap().style.anchor, Anchor::TopRight);
}

#[test]
fn a_screen_without_a_file_is_the_module_tree() {
    let module_tree = r#"{"nodes":[{"kind":"label","id":"m","text":"dynamic"}]}"#;
    let files = [("ui/f.ui", r#"(nodes: [(kind: "label", id: "f")])"#)];
    // The module's screen on layer 2, a file screen on layer 1: the file is drawn first.
    let mut rt = runtime(
        &scene(&[
            ("Dyn", "(layer: 2)"),
            ("File", r#"(source: "ui/f.ui", layer: 1)"#),
        ]),
        &files,
        guest(NOOP, "", NO_CMDS, Some(module_tree)),
    );
    rt.step(0.016).unwrap();
    assert_eq!(top_ids(&rt), ["f", "m"]);

    // Hiding the file-less screen hides the module tree.
    let mut rt = runtime(
        &scene(&[("Dyn", "(visible: false)")]),
        &[],
        guest(NOOP, "", NO_CMDS, Some(module_tree)),
    );
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_none());

    // With no file-less screen at all the module tree shows as before (E-30 is additive).
    let mut rt = runtime(
        &scene(&[("File", r#"(source: "ui/f.ui", layer: -1)"#)]),
        &files,
        guest(NOOP, "", NO_CMDS, Some(module_tree)),
    );
    rt.step(0.016).unwrap();
    assert_eq!(top_ids(&rt), ["f", "m"]);
}

#[test]
fn a_broken_ui_file_is_logged_once_and_the_rest_is_drawn() {
    let mut rt = runtime(
        &scene(&[
            ("Bad", r#"(source: "ui/bad.ui")"#),
            ("Missing", r#"(source: "ui/missing.ui")"#),
            ("Good", r#"(source: "ui/hud.ui")"#),
        ]),
        &[
            ("ui/bad.ui", r#"(nodes: [(kind: "slider")])"#),
            ("ui/hud.ui", HUD_FILE),
        ],
        guest(NOOP, "", NO_CMDS, None),
    );
    rt.step(0.016).unwrap();
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().unwrap().find("bag").is_some());
    let errors: Vec<String> = rt
        .world()
        .resource::<ConsoleLog>()
        .entries()
        .filter(|e| e.level == LogLevel::Error)
        .map(|e| e.message.clone())
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors
            .iter()
            .any(|e| e.contains("ui/bad.ui") && e.contains("slider"))
    );
    assert!(errors.iter().any(|e| e.contains("ui/missing.ui")));
}

#[test]
fn clicks_on_file_screens_do_not_pile_up_without_a_module_ui() {
    let mut rt = runtime(
        &scene(&[("Hud", r#"(source: "ui/hud.ui")"#)]),
        &[("ui/hud.ui", HUD_FILE)],
        guest(NOOP, "", NO_CMDS, None),
    );
    rt.queue_ui_click("bag");
    rt.step(0.016).unwrap();
    assert!(rt.pending_ui_clicks().is_empty());
}

// ------------------------------------------------------------------ the ABI (engine component 7)

// Ui: source 0 (u32 handle, 0 = the module's tree), visible 4 (bool), layer 8 (i32),
// anchor 12 (u32, 0 top_left .. 8 bottom_right). 16 bytes.

#[test]
fn a_module_reads_and_writes_ui() {
    // Every row: hide it, and copy the source handle into the layer.
    let body = "(i32.store (i32.add (local.get $a) (i32.const 4)) (i32.const 0))
                (i32.store (i32.add (local.get $a) (i32.const 8)) (i32.load (local.get $a)))
                (i32.store (i32.add (local.get $a) (i32.const 12)) (i32.const 8))";
    let mut rt = runtime(
        &scene(&[("Hud", r#"(source: "ui/hud.ui")"#)]),
        &[("ui/hud.ui", HUD_FILE)],
        guest(
            r#"{"id":0,"name":"hide","reads":["Ui"],"writes":["Ui"]}"#,
            body,
            NO_CMDS,
            None,
        ),
    );
    rt.step(0.016).unwrap();
    let e = ui_entities(&mut rt)[0];
    let ui = rt.world().get::<Ui>(e).unwrap().clone();
    assert!(!ui.visible);
    assert_eq!(ui.layer, 1, "the first file handle");
    assert_eq!(ui.anchor, UiAnchor::BottomRight);
    assert_eq!(ui.source, "ui/hud.ui", "the source is unchanged");
    assert!(rt.ui_document().is_none());
}

#[test]
fn an_anchor_outside_the_table_fails_the_system() {
    let mut rt = runtime(
        &scene(&[("Hud", "()")]),
        &[],
        guest(
            r#"{"id":0,"name":"bad","reads":[],"writes":["Ui"]}"#,
            "(i32.store (i32.add (local.get $a) (i32.const 12)) (i32.const 9))",
            NO_CMDS,
            None,
        ),
    );
    let err = format!("{:#}", rt.step(0.016).unwrap_err());
    assert!(err.contains("Ui") && err.contains("anchor"), "{err}");
}

#[test]
fn a_module_spawns_a_screen() {
    // Spawn a file-less screen on layer 3, anchored at the centre.
    let mut cmds = Vec::new();
    for w in [1u32, 2, 1, 0x8000_0007, 0, 1, 3, 4] {
        cmds.extend_from_slice(&w.to_le_bytes());
    }
    let module_tree = r#"{"nodes":[{"kind":"label","id":"m"}]}"#;
    let mut rt = runtime(
        "(entities: [])",
        &[],
        guest(
            r#"{"id":0,"name":"spawn","reads":[],"writes":[]}"#,
            "",
            &cmds,
            Some(module_tree),
        ),
    );
    rt.step(0.016).unwrap();
    let screens = ui_entities(&mut rt);
    assert_eq!(screens.len(), 1);
    let ui = rt.world().get::<Ui>(screens[0]).unwrap().clone();
    assert_eq!(
        ui,
        Ui {
            source: String::new(),
            visible: true,
            layer: 3,
            anchor: UiAnchor::Center,
        }
    );
    // The module tree is now that screen's, so it takes the screen's anchor.
    let doc = rt.ui_document().unwrap();
    assert_eq!(doc.find("m").unwrap().style.anchor, Anchor::Center);
}

#[test]
fn a_spawned_screen_with_an_unknown_source_handle_fails_the_system() {
    let mut cmds = Vec::new();
    for w in [1u32, 2, 1, 0x8000_0007, 99, 1, 0, 0] {
        cmds.extend_from_slice(&w.to_le_bytes());
    }
    let mut rt = runtime(
        "(entities: [])",
        &[],
        guest(
            r#"{"id":0,"name":"spawn","reads":[],"writes":[]}"#,
            "",
            &cmds,
            None,
        ),
    );
    let err = format!("{:#}", rt.step(0.016).unwrap_err());
    assert!(err.contains("99"), "{err}");
}
