//! P2/P3 (3DS): värden för en enhet med två skärmar: knappar till tangenter, tryck till klick i den
//! undre skärmens dokument, och två ritlistor som läggs ut om bara när något ändrats.

use std::collections::BTreeMap;
use std::sync::Arc;

use ymer_core::{AssetSource, Input, TextureId};
use ymer_game::game_runtime::GameRuntime;
use ymer_game::handheld::{Handheld, keys_for, pad};
use ymer_game::platform::Platform;
use ymer_game::render::load_assets;
use ymer_gfx::Backend;
use ymer_pica::sprites::Sprites;
use ymer_script::WasmEngine;
use ymer_ui::{Document, Node};

struct Mem(BTreeMap<String, Vec<u8>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    fn list(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

const TREE: &str = r#"{"nodes":[
  {"kind":"label","id":"hud","text":"HP 5"},
  {"kind":"button","id":"buy","text":"Ja","anchor":"top_left","offset":[100,40],"size":[80,40],"screen":1}]}"#;

fn runtime(tree: &str) -> GameRuntime {
    let esc = |s: &str| -> String { s.bytes().map(|b| format!("\\{b:02x}")).collect() };
    let desc = r#"{"components":[],"systems":[]}"#;
    let wat = format!(
        r#"(module
  (memory (export "memory") 2)
  (data (i32.const 1024) "{}") (data (i32.const 2048) "{}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  (func (export "ymer_ui") (param f32 i32 i32) (result i64)
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {}))))"#,
        esc(desc),
        esc(tree),
        desc.len(),
        tree.len()
    );
    let ron = r#"GameManifest(format: 1, name: "H", module: "g.wasm", start_scene: "s.scene")"#;
    let files = [
        ("game.ron", ron.as_bytes().to_vec()),
        ("g.wasm", wat.into_bytes()),
        ("s.scene", b"(entities: [])".to_vec()),
    ];
    let source = Mem(files.into_iter().map(|(p, b)| (p.to_string(), b)).collect());
    GameRuntime::load_for_platform(
        Arc::new(source),
        &[],
        WasmEngine::default(),
        Platform::Nintendo3ds,
    )
    .unwrap()
}

fn host(rt: &mut GameRuntime) -> (Handheld, Sprites, ymer_gfx::Assets) {
    let mut sprites = Sprites::default();
    let white = sprites.add_texture(&[255; 256], 8, 8, "vit");
    assert_eq!(white, TextureId(0));
    let assets = load_assets(&mut sprites, rt.source().as_ref());
    let host = Handheld::new(rt, &mut sprites, &assets).unwrap();
    (host, sprites, assets)
}

#[test]
fn buttons_are_the_keys_the_game_reads() {
    assert_eq!(keys_for(pad::A | pad::Y), ["Digit1", "Digit4"]);
    // Styrkors och cirkelplatta är samma tangent, en gång.
    assert_eq!(
        keys_for(pad::DUP | pad::CPAD_UP | pad::DLEFT),
        ["KeyA", "KeyW"]
    );
    assert_eq!(
        keys_for(pad::R | pad::L | pad::SELECT),
        ["Escape", "KeyI", "KeyM"]
    );
    assert!(keys_for(pad::START | pad::TOUCH).is_empty(), "värdens egna");
}

#[test]
fn a_held_button_is_pressed_once_and_released() {
    let mut rt = runtime(TREE);
    let (mut host, ..) = host(&mut rt);
    let input = |rt: &GameRuntime| rt.world().resource::<Input>().clone();
    host.input(&mut rt, pad::CPAD_RIGHT, None);
    assert!(input(&rt).just_pressed("KeyD") && input(&rt).is_down("KeyD"));
    host.step(&mut rt, 0.05).unwrap();
    host.input(&mut rt, pad::DRIGHT, None);
    assert!(input(&rt).is_down("KeyD") && !input(&rt).just_pressed("KeyD"));
    host.step(&mut rt, 0.05).unwrap();
    host.input(&mut rt, 0, None);
    assert!(!input(&rt).is_down("KeyD") && input(&rt).just_released("KeyD"));
}

#[test]
fn a_tap_on_the_lower_screen_clicks_the_button_there() {
    let mut rt = runtime(TREE);
    let (mut host, mut sprites, assets) = host(&mut rt);
    host.step(&mut rt, 0.05).unwrap();
    host.draw(&mut rt, &mut sprites, &assets, "");
    // Knappen ligger på (100, 40) + (80, 40) punkter = (50, 20) + (40, 20) pixlar.
    host.input(&mut rt, 0, Some([70.0, 30.0]));
    assert!(
        rt.pending_ui_clicks().is_empty(),
        "klicket kommer när pennan lyfts"
    );
    host.step(&mut rt, 0.05).unwrap();
    host.input(&mut rt, 0, None);
    assert_eq!(rt.pending_ui_clicks(), ["buy"]);
    host.step(&mut rt, 0.05).unwrap();
    // Bredvid knappen.
    host.input(&mut rt, 0, Some([10.0, 200.0]));
    host.input(&mut rt, 0, None);
    assert!(rt.pending_ui_clicks().is_empty());
}

#[test]
fn each_screen_gets_its_own_list() {
    let mut rt = runtime(TREE);
    let (mut host, mut sprites, assets) = host(&mut rt);
    host.step(&mut rt, 0.05).unwrap();
    let (top, bottom) = host.draw(&mut rt, &mut sprites, &assets, "fps 15");
    assert_eq!(
        top.ui_items.len(),
        3,
        "HP 5 är tre glyfer och ett mellanslag"
    );
    // Knappens yta, "Ja" och raden "fps 15" (fem glyfer).
    assert_eq!(bottom.ui_items.len(), 1 + 2 + 5);
    let again = host.draw(&mut rt, &mut sprites, &assets, "fps 15");
    assert_eq!((again.0.ui_items.len(), again.1.ui_items.len()), (3, 8));
}

#[test]
fn text_is_never_smaller_than_the_screen_can_show_and_sits_on_whole_pixels() {
    let tree = r#"{"nodes":[{"kind":"label","text":"H","font_size":6,"offset":[7,7]}]}"#;
    let mut rt = runtime(tree);
    let (mut host, mut sprites, assets) = host(&mut rt);
    host.step(&mut rt, 0.05).unwrap();
    let (top, _) = host.draw(&mut rt, &mut sprites, &assets, "");
    let t = top.ui_items[0].transform;
    let (w, h) = (t.x_axis.x, -t.y_axis.y);
    // "H" i DejaVu är 0,73 em: 3 punkter hade gett 2 pixlar.
    assert!(h >= 5.0, "{h}");
    let left = t.w_axis.x - w / 2.0;
    let up = t.w_axis.y - h / 2.0;
    assert_eq!((left.fract(), up.fract()), (0.0, 0.0));
}

#[test]
fn an_empty_lower_screen_shows_the_hosts_own_page() {
    let mut rt = runtime(r#"{"nodes":[]}"#);
    let (mut host, mut sprites, assets) = host(&mut rt);
    host.idle = Some(Document::new(Node::button("bag:toggle", "V")));
    host.step(&mut rt, 0.05).unwrap();
    let (_, bottom) = host.draw(&mut rt, &mut sprites, &assets, "");
    assert_eq!(bottom.ui_items.len(), 1);
    host.input(&mut rt, 0, Some([2.0, 2.0]));
    host.input(&mut rt, 0, None);
    assert_eq!(rt.pending_ui_clicks(), ["bag:toggle"]);
}
