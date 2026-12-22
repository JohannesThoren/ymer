//! E-35: en plattforms egna filer (`platform/<namn>/...`) går före spelets vanliga, `platform()`
//! säger vilken plattform det är, och en andra skärm får egna noder (`screen: 1`) i UI-trädet.

use std::collections::BTreeMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_game::game_runtime::GameRuntime;
use ymer_game::platform::{Platform, PlatformAssets};
use ymer_script::WasmEngine;

#[derive(Default, Clone)]
struct Mem(BTreeMap<String, Vec<u8>>);

impl Mem {
    fn with(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.0.insert(path.into(), bytes.into());
        self
    }
}

impl AssetSource for Mem {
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

fn files() -> Mem {
    Mem::default()
        .with("art/a.png", "stor a")
        .with("art/b.png", "stor b")
        .with("platform/3ds/art/a.png", "liten a")
        .with("assets/art/c.png", "stor c")
        .with("assets/platform/3ds/art/c.png", "liten c")
        .with("assets/platform/3ds/art/only.png", "bara 3ds")
        .with("assets/platform/web/art/c.png", "webbens c")
}

#[test]
fn a_platform_file_overrides_the_plain_one() {
    let on_3ds = PlatformAssets::new(Arc::new(files()), Platform::Nintendo3ds);
    let read = |p: &str| on_3ds.read(p).map(|b| String::from_utf8(b).unwrap()).ok();
    assert_eq!(read("art/a.png").as_deref(), Some("liten a"));
    assert_eq!(read("art/b.png").as_deref(), Some("stor b"));
    // Varianten får också ligga i den översta katalogen: `ymer export` packar `assets/` och
    // `scenes/` för sig.
    assert_eq!(read("assets/art/c.png").as_deref(), Some("liten c"));
    assert_eq!(read("assets/art/only.png").as_deref(), Some("bara 3ds"));
    assert!(on_3ds.exists("assets/art/only.png"));
    assert!(!on_3ds.exists("assets/art/missing.png"));
    assert_eq!(
        on_3ds.read("saknas").unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn the_listing_has_the_names_the_game_uses_once_each() {
    let on_3ds = PlatformAssets::new(Arc::new(files()), Platform::Nintendo3ds);
    assert_eq!(
        on_3ds.list("", "png"),
        [
            "art/a.png",
            "art/b.png",
            "assets/art/c.png",
            "assets/art/only.png"
        ]
    );
    assert_eq!(on_3ds.list("assets/", "png").len(), 2);
}

// ------------------------------------------------------------------ GameRuntime

const RON: &str =
    r#"GameManifest(format: 1, name: "P", module: "game.wasm", start_scene: "s.scene")"#;
const DESC: &str = r#"{"components":[],"systems":[]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// `ymer_ui` ger trädet i `tree` om `cond` är sant, annars ett tomt svar.
fn game(cond: &str, tree: &str) -> Mem {
    let wat = format!(
        r#"(module
  (import "ymer" "platform" (func $platform (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{desc}")
  (data (i32.const 2048) "{tree}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {dlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  (func (export "ymer_ui") (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (if (result i64) {cond}
      (then (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {tlen})))
      (else (i64.const 0)))))"#,
        desc = esc(DESC.as_bytes()),
        tree = esc(tree.as_bytes()),
        dlen = DESC.len(),
        tlen = tree.len(),
    );
    Mem::default()
        .with("game.ron", RON)
        .with("game.wasm", wat)
        .with("s.scene", "(entities: [])")
}

fn load(files: Mem, platform: Platform) -> GameRuntime {
    GameRuntime::load_for_platform(Arc::new(files), &[], WasmEngine::default(), platform)
        .unwrap_or_else(|e| panic!("{e:#}"))
}

const HELLO: &str = r#"{"nodes":[{"kind":"label","text":"hej"}]}"#;

#[test]
fn the_module_is_told_the_platform() {
    let is_3ds = "(i32.eq (call $platform) (i32.const 3))";
    for (platform, shown) in [(Platform::Native, false), (Platform::Nintendo3ds, true)] {
        let mut rt = load(game(is_3ds, HELLO), platform);
        rt.step(0.1).unwrap();
        assert_eq!(rt.ui_document().is_some(), shown, "{platform:?}");
        assert_eq!(rt.platform(), platform);
    }
}

#[test]
fn the_start_scene_and_the_games_files_come_from_the_platform() {
    let files = game("(i32.const 0)", HELLO).with(
        "platform/3ds/s.scene",
        r#"(entities: [(id: 1, components: {"Name": ("Liten")})])"#,
    );
    let count = |mut rt: GameRuntime| rt.save_scene().entities.len();
    assert_eq!(count(load(files.clone(), Platform::Native)), 0);
    assert_eq!(count(load(files, Platform::Nintendo3ds)), 1);
}

const TWO: &str = r#"{"nodes":[
  {"kind":"label","id":"hud","text":"hud"},
  {"kind":"label","id":"bag","text":"bag","screen":1}]}"#;

#[test]
fn a_second_screen_gets_the_nodes_that_ask_for_it() {
    let mut rt = load(game("(i32.const 1)", TWO), Platform::Nintendo3ds);
    rt.set_second_screen(Some([640.0, 480.0]));
    rt.step(0.1).unwrap();
    let (top, second) = (rt.ui_document().unwrap(), rt.ui_document_second().unwrap());
    assert!(top.find("hud").is_some() && top.find("bag").is_none());
    assert!(second.find("bag").is_some() && second.find("hud").is_none());
}

#[test]
fn without_a_second_screen_everything_is_on_the_only_one() {
    let mut rt = load(game("(i32.const 1)", TWO), Platform::Native);
    rt.step(0.1).unwrap();
    let doc = rt.ui_document().unwrap();
    assert!(doc.find("hud").is_some() && doc.find("bag").is_some());
    assert!(rt.ui_document_second().is_none());
}

#[test]
fn the_module_is_told_the_second_screens_size() {
    // Blobben: bredd, höjd, skala, 0 klick, 0 ändringar, flaggor, sedan den andra skärmen.
    // Flaggans bit 1 säger att den följer.
    let told = "(i32.and
        (i32.eq (local.get $len) (i32.const 32))
        (i32.and
          (i32.eq (i32.and (i32.load (i32.add (local.get $ptr) (i32.const 20))) (i32.const 2)) (i32.const 2))
          (f32.eq (f32.load (i32.add (local.get $ptr) (i32.const 28))) (f32.const 480))))";
    let mut rt = load(game(told, HELLO), Platform::Nintendo3ds);
    rt.set_second_screen(Some([640.0, 480.0]));
    rt.step(0.1).unwrap();
    assert!(rt.ui_document().is_some());

    // Utan andra skärm är blobben som förut: 24 byte och bit 1 släckt.
    let plain = "(i32.and
        (i32.eq (local.get $len) (i32.const 24))
        (i32.eqz (i32.and (i32.load (i32.add (local.get $ptr) (i32.const 20))) (i32.const 2))))";
    let mut rt = load(game(plain, HELLO), Platform::Native);
    rt.step(0.1).unwrap();
    assert!(rt.ui_document().is_some());
}

#[test]
fn the_revision_changes_only_when_the_document_does() {
    let mut rt = load(game("(i32.const 1)", TWO), Platform::Nintendo3ds);
    rt.step(0.1).unwrap();
    let first = rt.ui_revision();
    rt.set_second_screen(Some([640.0, 480.0]));
    rt.step(0.1).unwrap();
    assert_ne!(rt.ui_revision(), first, "delat på två skärmar");
}

#[test]
fn screen_is_only_for_top_nodes_and_only_zero_or_one() {
    let err = |json: &str| {
        format!(
            "{:#}",
            ymer_game::game_ui::parse_ui_tree(json.as_bytes()).unwrap_err()
        )
    };
    assert!(err(r#"{"nodes":[{"kind":"label","screen":2}]}"#).contains("screen"));
    assert!(
        err(r#"{"nodes":[{"kind":"panel","children":[{"kind":"label","screen":1}]}]}"#)
            .contains("screen")
    );
}
