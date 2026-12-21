//! UI across the module boundary: the module returns a JSON UI tree from `ymer_ui`, the runtime
//! builds a `ymer-ui` tree, and clicks come back on the next frame. WAT modules; no GPU.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::World;
use ymer_core::{AssetSource, Time};
use ymer_runtime::doc_host::{DocumentView, run_ui_frame};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::game_ui::{ROOT_ID, parse_ui_tree};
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

const GAME_RON: &str = r#"GameManifest(
    format: 1,
    name: "Ui",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;
const SCENE: &str = "(entities: [])";
const DESC: &str = r#"{"components":[],"systems":[]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A module whose `ymer_ui` always returns `tree` (JSON kept at 2048).
fn fixed_ui(tree: &str) -> Vec<u8> {
    module(
        &format!(
            "(i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {}))",
            tree.len()
        ),
        tree.as_bytes(),
    )
}

fn module(ui_body: &str, blob: &[u8]) -> Vec<u8> {
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  (func (export "ymer_ui") (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    {ui_body}))"#,
        json = esc(DESC.as_bytes()),
        blob = esc(blob),
        jlen = DESC.len(),
    )
    .into_bytes()
}

/// A module that counts the clicks it is told about: `ymer_ui` adds the click count of its
/// input (u32 at offset 12) to the ASCII digit that follows `"text":"` of node `n` in `tpl`,
/// and returns `tpl`, so the label shows the running total (0 to 9).
fn click_counter(tpl: &str) -> Vec<u8> {
    let at = 2048 + tpl.find(r#""0""#).expect("template has a \"0\" text") + 1;
    let body = format!(
        r#"(i32.store8 (i32.const {at})
             (i32.add (i32.load8_u (i32.const {at}))
                      (i32.load (i32.add (local.get $ptr) (i32.const 12)))))
           (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {len}))"#,
        len = tpl.len()
    );
    module(&body, tpl.as_bytes())
}

const COUNTER: &str = r#"{"nodes":[{"kind":"label","id":"n","text":"0"}]}"#;

fn runtime(wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), SCENE.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

fn doc(rt: &GameRuntime) -> Document {
    rt.ui_document().expect("a UI document")
}

const HUD: &str = r##"{"version":1,"nodes":[
  {"kind":"label","id":"clock","text":"t = 0","anchor":"top_left","offset":[8,6],"font_size":20,"color":"#ffeecc"},
  {"kind":"panel","id":"menu","anchor":"bottom_right","padding":8,"gap":4,"background":"#202030cc","children":[
     {"kind":"button","id":"reset","text":"Reset","size":[120,32]},
     {"kind":"bar","id":"hp","value":0.25,"fill":"#aa3333","size":[120,10]}]},
  {"kind":"image","id":"logo","image":"ui/logo.png","anchor":"top_right","size":[64,64]}
]}"##;

#[test]
fn json_becomes_a_node_tree() {
    let mut rt = runtime(fixed_ui(HUD));
    rt.step(0.016).unwrap();
    let d = doc(&rt);
    assert_eq!(d.root.id, ROOT_ID);
    assert_eq!(d.root.style.layout, Layout::Stack);
    assert_eq!(d.root.children.len(), 3);

    let clock = d.find("clock").unwrap();
    assert_eq!(clock.kind.text(), Some("t = 0"));
    assert_eq!(clock.style.anchor, Anchor::TopLeft);
    assert_eq!(clock.style.offset, Vec2::new(8.0, 6.0));
    assert_eq!(clock.style.font_size, 20.0);

    let menu = d.find("menu").unwrap();
    assert_eq!(menu.style.anchor, Anchor::BottomRight);
    assert_eq!(menu.style.padding, Edges::all(8.0));
    assert_eq!(menu.style.gap, 4.0);
    assert_eq!(menu.children.len(), 2);

    let reset = d.find("reset").unwrap();
    assert!(matches!(reset.kind, Kind::Button { .. }));
    assert_eq!(reset.kind.text(), Some("Reset"));
    assert_eq!(reset.style.width, Size::Fixed(120.0));
    let hp = d.find("hp").unwrap();
    assert!(matches!(hp.kind, Kind::Bar { value, .. } if value == 0.25));
    assert!(
        matches!(&d.find("logo").unwrap().kind, Kind::Image { source } if source == "ui/logo.png")
    );
}

#[test]
fn a_module_without_ymer_ui_has_no_ui() {
    // Same module but without the export: build by renaming the export.
    let wasm = String::from_utf8(fixed_ui("{}"))
        .unwrap()
        .replace("\"ymer_ui\"", "\"other\"");
    let mut rt = runtime(wasm.into_bytes());
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_none());
}

#[test]
fn empty_blob_clears_the_ui() {
    let mut rt = runtime(module("(i64.const 0)", &[]));
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_none());
}

#[test]
fn clicks_reach_the_module_on_the_next_frame() {
    let mut rt = runtime(click_counter(COUNTER));
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("0"));
    rt.queue_ui_click("reset");
    rt.queue_ui_click("again");
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("2"));
    // Clicks are consumed: a frame without clicks adds nothing.
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("2"));
}

#[test]
fn a_real_click_on_the_drawn_button_comes_back() {
    // Button "go" at the top left, 100x40, and a label counting the clicks the module got.
    let tpl = r#"{"nodes":[{"kind":"button","id":"go","text":"Go","size":[100,40]},
        {"kind":"label","id":"n","text":"0","anchor":"bottom_left"}]}"#;
    let mut rt = runtime(click_counter(tpl));
    let mut view = rt.ui_view();
    let mut state = State::default();
    let mut world = World::new();
    rt.step(0.016).unwrap();

    let m = MonospaceMetrics::default();
    let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
    let at = Vec2::new(50.0, 20.0);
    let press = Pointer {
        position: at,
        down: true,
        pressed: true,
        ..Default::default()
    };
    let release = Pointer {
        position: at,
        released: true,
        ..Default::default()
    };
    assert!(run_ui_frame(&mut view, &mut state, &mut world, viewport, press, &m).is_some());
    run_ui_frame(&mut view, &mut state, &mut world, viewport, release, &m);
    assert_eq!(rt.pending_ui_clicks(), ["go"]);
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("1"));
    assert!(rt.pending_ui_clicks().is_empty());
    // A press that misses the button sends nothing.
    let miss = Pointer {
        position: Vec2::new(400.0, 300.0),
        down: true,
        pressed: true,
        ..Default::default()
    };
    run_ui_frame(&mut view, &mut state, &mut world, viewport, miss, &m);
    assert!(rt.pending_ui_clicks().is_empty());
}

#[test]
fn viewport_from_the_view_is_reported() {
    let rt = runtime(fixed_ui(HUD));
    let mut view = rt.ui_view();
    assert_eq!(rt.ui_viewport(), None);
    view.viewport(Rect::new(0.0, 0.0, 640.0, 360.0));
    assert_eq!(rt.ui_viewport(), Some([640.0, 360.0]));
}

#[test]
fn time_is_advanced_by_step() {
    let mut rt = runtime(fixed_ui(HUD));
    assert_eq!(rt.world().resource::<Time>().elapsed_seconds(), 0.0);
    rt.step(0.5).unwrap();
    rt.step(0.25).unwrap();
    assert_eq!(rt.world().resource::<Time>().elapsed_seconds(), 0.75);
    assert_eq!(rt.world().resource::<Time>().delta_seconds(), 0.25);
}

// ---------------------------------------------------------------- validation

fn err_of(json: &str) -> String {
    format!("{:#}", parse_ui_tree(json.as_bytes()).unwrap_err())
}

#[test]
fn malformed_trees_name_the_node_and_the_field() {
    let e = err_of(
        r#"{"nodes":[{"kind":"label","text":"a"},{"kind":"panel","children":[{"kind":"blob"}]}]}"#,
    );
    assert!(
        e.contains("nodes[1].children[0]") && e.contains("kind"),
        "{e}"
    );

    let e = err_of(r#"{"nodes":[{"kind":"label","id":"hp","anchor":"middle"}]}"#);
    assert!(
        e.contains("nodes[0]") && e.contains("\"hp\"") && e.contains("anchor"),
        "{e}"
    );

    let e = err_of(r#"{"nodes":[{"kind":"label","size":[10,"huge"]}]}"#);
    assert!(e.contains("size"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"label","color":"red"}]}"#);
    assert!(e.contains("color") && e.contains("#rrggbb"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"button","text":"x"}]}"#);
    assert!(e.contains("id"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"label","id":"a"},{"kind":"label","id":"a"}]}"#);
    assert!(e.contains("nodes[1]") && e.contains("används redan"), "{e}");

    let e = err_of(r##"{"nodes":[{"kind":"label","colour":"#ffffff"}]}"##);
    assert!(e.contains("colour") && e.contains("okänt"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"label","children":[]}]}"#);
    assert!(e.contains("children"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"image"}]}"#);
    assert!(e.contains("image"), "{e}");

    let e = err_of(r#"{"version":2,"nodes":[]}"#);
    assert!(e.contains("version"), "{e}");

    let e = err_of(r#"{"nodes":[{"kind":"label","font_size":-3}]}"#);
    assert!(e.contains("font_size"), "{e}");

    assert!(err_of("not json").contains("JSON"));
    assert!(err_of("[]").contains("nodes"));
    assert!(err_of(r#"{"nodes":5}"#).contains("nodes"));
    assert!(err_of(r#"{"nodes":[7]}"#).contains("nodes[0]"));
}

#[test]
fn limits_are_errors_not_panics() {
    // Too deep.
    let mut s = String::from(r#"{"kind":"label"}"#);
    for _ in 0..40 {
        s = format!(r#"{{"kind":"panel","children":[{s}]}}"#);
    }
    let e = err_of(&format!(r#"{{"nodes":[{s}]}}"#));
    assert!(e.contains("djupare"), "{e}");
    // Too many nodes.
    let many = vec![r#"{"kind":"spacer"}"#; 2100].join(",");
    let e = err_of(&format!(r#"{{"nodes":[{many}]}}"#));
    assert!(e.contains("noder"), "{e}");
    // Too large.
    let big = format!(
        r#"{{"nodes":[{{"kind":"label","text":"{}"}}]}}"#,
        "x".repeat(2 << 20)
    );
    assert!(err_of(&big).contains("byte"));
    // Non-UTF-8 and garbage never panic.
    assert!(parse_ui_tree(&[0xff, 0xfe, 0x00]).is_err());
}

#[test]
fn nine_slice_sizes_and_edges_parse() {
    let t = parse_ui_tree(
        br##"{"nodes":[{"kind":"panel","id":"p","size":["50%","fill"],"padding":[4,2],
            "nine_slice":{"image":"ui/frame.png","size":[48,48],"border":12}}]}"##,
    )
    .unwrap();
    let p = t.find("p").unwrap();
    assert_eq!(p.style.width, Size::Fraction(0.5));
    assert_eq!(p.style.height, Size::Fill);
    assert_eq!(p.style.padding, Edges::new(4.0, 4.0, 2.0, 2.0));
    let ns = p.style.background_image.as_ref().unwrap();
    assert_eq!(
        (ns.source.as_str(), ns.size, ns.border),
        ("ui/frame.png", (48.0, 48.0), 12.0)
    );
    assert!(
        err_of(
            r#"{"nodes":[{"kind":"panel","nine_slice":{"image":"a","size":[10,10],"border":8}}]}"#
        )
        .contains("border")
    );
}

#[test]
fn malformed_tree_from_the_module_is_an_error_and_keeps_the_last_good_ui() {
    // First call returns a good tree, later calls return garbage: swap the blob in memory by
    // making the module overwrite its own blob after the first call.
    let good = r#"{"nodes":[{"kind":"label","id":"ok","text":"x"}]}"#;
    let body = format!(
        r#"(local $r i64)
           (local.set $r (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {len})))
           (if (i32.load8_u (i32.const 3000))
             (then (i32.store8 (i32.const 2048) (i32.const 0x7b))
                   (i32.store8 (i32.const 2049) (i32.const 0x7b))))
           (i32.store8 (i32.const 3000) (i32.const 1))
           (local.get $r)"#,
        len = good.len()
    );
    // The first call is good; from the second call on the blob starts with "{{" (invalid JSON).
    let mut rt = runtime(module(&body, good.as_bytes()));
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().unwrap().find("ok").is_some());
    let err = format!("{:#}", rt.step(0.016).unwrap_err());
    assert!(err.contains("ymer_ui"), "{err}");
    assert!(
        rt.ui_document().unwrap().find("ok").is_some(),
        "last good UI is kept"
    );
}

#[test]
fn step_ticked_leaves_time_to_the_host() {
    let mut rt = runtime(fixed_ui(HUD));
    rt.world_mut()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(100));
    rt.step_ticked().unwrap();
    assert_eq!(rt.world().resource::<Time>().elapsed_seconds(), 0.1);
    assert!(rt.ui_document().is_some());
}

#[test]
fn module_ui_numbers_are_range_checked() {
    // font_size 1..=512.
    for bad in ["0", "0.5", "513", "100000", "1e9"] {
        let e = err_of(&format!(
            r#"{{"nodes":[{{"kind":"label","font_size":{bad}}}]}}"#
        ));
        assert!(
            e.contains("nodes[0]") && e.contains("font_size"),
            "{bad}: {e}"
        );
    }
    for ok in ["1", "16", "512"] {
        assert!(
            parse_ui_tree(
                format!(r#"{{"nodes":[{{"kind":"label","font_size":{ok}}}]}}"#).as_bytes()
            )
            .is_ok(),
            "{ok}"
        );
    }
    // Any number beyond +-1e6 is refused, naming the node and the field.
    for (field, value) in [
        ("offset", "[2000000,0]"),
        ("offset", "[0,-1e7]"),
        ("size", "[1e9,10]"),
        ("padding", "[5000000,0,0,0]"),
        ("gap", "1e7"),
        ("radius", "1e12"),
    ] {
        let e = err_of(&format!(
            r#"{{"nodes":[{{"kind":"panel","{field}":{value}}}]}}"#
        ));
        assert!(e.contains("nodes[0]") && e.contains(field), "{field}: {e}");
    }
    assert!(parse_ui_tree(br#"{"nodes":[{"kind":"panel","offset":[1000000,-1000000]}]}"#).is_ok());
}

// ------------------------------------------------------------ E-13: text_field

#[test]
fn text_field_parses_with_value_placeholder_and_password() {
    let tree = parse_ui_tree(
        r#"{"nodes":[{"kind":"text_field","id":"name","value":"Åsa","placeholder":"Name","password":true,"size":[200,28]}]}"#
            .as_bytes(),
    )
    .unwrap();
    let doc = Document::new(tree);
    let node = doc.find("name").expect("the field");
    match &node.kind {
        Kind::TextInput {
            text,
            placeholder,
            secret,
        } => {
            assert_eq!(text, "Åsa");
            assert_eq!(placeholder, "Name");
            assert!(*secret);
        }
        other => panic!("expected a text input, got {other:?}"),
    }
    let plain = parse_ui_tree(br#"{"nodes":[{"kind":"text_field","id":"q"}]}"#).unwrap();
    let doc = Document::new(plain);
    assert!(matches!(&doc.find("q").unwrap().kind,
        Kind::TextInput { text, secret: false, .. } if text.is_empty()));
}

#[test]
fn malformed_text_fields_name_the_node_and_the_field() {
    let cases: &[(&str, &str)] = &[
        (r#"{"nodes":[{"kind":"text_field"}]}"#, "id"),
        (
            r#"{"nodes":[{"kind":"text_field","id":"a","value":3}]}"#,
            "value",
        ),
        (
            r#"{"nodes":[{"kind":"text_field","id":"a","password":"yes"}]}"#,
            "password",
        ),
        (
            r#"{"nodes":[{"kind":"label","placeholder":"x"}]}"#,
            "placeholder",
        ),
        (
            r#"{"nodes":[{"kind":"button","id":"b","password":true}]}"#,
            "password",
        ),
        (r#"{"nodes":[{"kind":"bar","value":"full"}]}"#, "value"),
    ];
    for (json, field) in cases {
        let err = err_of(json);
        assert!(err.contains(field), "{json}: {err}");
    }
}

/// A module that counts the text field changes it is told about (u32 at offset 16 when there
/// are no clicks) like `click_counter` counts clicks.
fn change_counter(tpl: &str) -> Vec<u8> {
    let at = 2048 + tpl.find(r#""0""#).expect("template has a \"0\" text") + 1;
    let body = format!(
        r#"(i32.store8 (i32.const {at})
             (i32.add (i32.load8_u (i32.const {at}))
                      (i32.load (i32.add (local.get $ptr) (i32.const 16)))))
           (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {len}))"#,
        len = tpl.len()
    );
    module(&body, tpl.as_bytes())
}

#[test]
fn typing_in_a_text_field_reports_the_new_value_on_the_next_frame() {
    let tpl = r#"{"nodes":[{"kind":"text_field","id":"name","value":"","size":[200,30]},
        {"kind":"label","id":"n","text":"0","anchor":"bottom_left"}]}"#;
    let mut rt = runtime(change_counter(tpl));
    rt.step(0.016).unwrap();
    let mut view = rt.ui_view();
    let mut state = State::default();
    let mut world = World::new();
    let m = MonospaceMetrics::default();
    let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
    let at = Vec2::new(20.0, 15.0);
    // Click into the field, then type two characters.
    let press = Pointer {
        position: at,
        down: true,
        pressed: true,
        ..Default::default()
    };
    let release = Pointer {
        position: at,
        released: true,
        ..Default::default()
    };
    run_ui_frame(&mut view, &mut state, &mut world, viewport, press, &m);
    run_ui_frame(&mut view, &mut state, &mut world, viewport, release, &m);
    let input = ymer_ui::Input {
        pointer: Pointer {
            position: at,
            ..Default::default()
        },
        text: "åb".to_string(),
        ..Default::default()
    };
    ymer_runtime::doc_host::run_ui_frame_with_input(
        &mut view, &mut state, &mut world, viewport, &input, &m,
    );
    assert!(rt.pending_ui_clicks().is_empty(), "typing is not a click");
    assert_eq!(
        rt.pending_ui_changes(),
        [("name".to_string(), "åb".to_string())]
    );
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("1"));
    assert!(rt.pending_ui_changes().is_empty(), "consumed");

    // Two changes of one field before a step: only the last value is sent.
    rt.queue_ui_change("name", "x");
    rt.queue_ui_change("name", "xy");
    assert_eq!(
        rt.pending_ui_changes(),
        [("name".to_string(), "xy".to_string())]
    );
    rt.step(0.016).unwrap();
    assert_eq!(doc(&rt).find("n").unwrap().kind.text(), Some("2"));
}

// ------------------------------------------------------------ P5: oförändrat UI-träd

/// A module that answers `=` (the same tree as last time) whenever the runtime offers it (the
/// input blob's last word has bit 0 set), otherwise the whole `tpl`. Its `"0"` text is counted up
/// each time the whole tree is sent, so the text says how many times that happened.
fn says_unchanged(tpl: &str) -> Vec<u8> {
    let at = 2048 + tpl.find(r#""0""#).expect("template has a \"0\" text") + 1;
    let body = format!(
        r#"(if (result i64)
             (i32.and (i32.load (i32.sub (i32.add (local.get $ptr) (local.get $len)) (i32.const 4)))
                      (i32.const 1))
             (then (i32.store8 (i32.const 1000) (i32.const 61))
                   (i64.or (i64.shl (i64.const 1000) (i64.const 32)) (i64.const 1)))
             (else (i32.store8 (i32.const {at})
                      (i32.add (i32.load8_u (i32.const {at})) (i32.const 1)))
                   (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {len}))))"#,
        len = tpl.len()
    );
    module(&body, tpl.as_bytes())
}

#[test]
fn an_unchanged_answer_keeps_the_previous_tree() {
    let mut rt = runtime(says_unchanged(COUNTER));
    // Första bildrutan har runtimen inget träd: flaggan är 0 och modulen skickar allt.
    rt.step(0.016).unwrap();
    let first = doc(&rt);
    assert_eq!(first.find("n").unwrap().kind.text(), Some("1"));
    // Sedan svarar modulen `=`, och dokumentet ligger kvar.
    for _ in 0..3 {
        rt.step(0.016).unwrap();
        assert_eq!(doc(&rt), first);
    }
}

#[test]
fn an_unchanged_answer_that_was_not_offered_is_an_error() {
    // `=` på första bildrutan: runtimen har inget träd att behålla.
    let mut rt = runtime(fixed_ui("="));
    let err = format!("{:#}", rt.step(0.016).unwrap_err());
    assert!(err.contains("ymer_ui"), "{err}");
}

#[test]
fn a_new_anchor_for_the_modules_screen_asks_for_the_whole_tree_again() {
    use ymer_core::{Ui, UiAnchor};
    let mut rt = runtime(says_unchanged(COUNTER));
    let screen = rt
        .world_mut()
        .spawn(Ui {
            visible: true,
            anchor: UiAnchor::TopLeft,
            ..Default::default()
        })
        .id();
    rt.step(0.016).unwrap();
    rt.step(0.016).unwrap();
    let before = doc(&rt).find("n").unwrap().style.anchor;
    rt.world_mut().get_mut::<Ui>(screen).unwrap().anchor = UiAnchor::BottomRight;
    rt.step(0.016).unwrap();
    let after = doc(&rt).find("n").unwrap().style.anchor;
    assert_ne!(
        before, after,
        "ankaret ska följa skärmen även om trädet är oförändrat"
    );
}

#[test]
fn hiding_the_screen_hides_an_unchanged_tree() {
    use ymer_core::Ui;
    let mut rt = runtime(says_unchanged(COUNTER));
    let screen = rt
        .world_mut()
        .spawn(Ui {
            visible: true,
            ..Default::default()
        })
        .id();
    rt.step(0.016).unwrap();
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_some());
    rt.world_mut().get_mut::<Ui>(screen).unwrap().visible = false;
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_none());
    rt.world_mut().get_mut::<Ui>(screen).unwrap().visible = true;
    rt.step(0.016).unwrap();
    assert!(rt.ui_document().is_some());
}
