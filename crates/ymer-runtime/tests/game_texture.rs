//! E-1: a module picks a sprite's image: `texture_id(name)` gives a stable handle for a file
//! in the game (0 = white), and the engine component `SpriteTexture { texture_id }` reads and
//! writes the sprite's texture through it. Scenes keep storing the name. WAT guests.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::{AssetSource, Sprite};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{DynamicComponent, DynamicValue};

struct Mem(HashMap<String, Vec<u8>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }
    fn list(&self, prefix: &str, ext: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .0
            .keys()
            .filter(|n| n.starts_with(prefix))
            .filter(|n| ext.is_empty() || n.ends_with(&format!(".{ext}")))
            .cloned()
            .collect();
        v.sort();
        v
    }
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// Strings: 3000 "t/hero.png" (10), 3100 "t/wall.png" (10), 3200 "t/none.png" (10),
/// 3300 "../x.png" (8). `sys` is the systems JSON, `body` runs once per row with `$a` at the
/// row's first column; `cmds` (count first) is written after the rows.
fn module(sys: &str, body: &str, cmds: &[u8]) -> Vec<u8> {
    let json = format!(
        r#"{{"components":[{{"name":"Probe","fields":[{{"name":"v","type":"u32x4"}}],"default":{{"v":[0,0,0,0]}}}}],"systems":[{sys}]}}"#
    );
    let tail = if cmds.is_empty() {
        "(i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))"
            .to_string()
    } else {
        format!(
            "(memory.copy (i32.add (local.get $out) (local.get $len)) (i32.const 2048) (i32.const {n}))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {n}))))",
            n = cmds.len()
        )
    };
    format!(
        r#"(module
  (import "ymer" "texture_id" (func $tex (param i32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{cmds_esc}")
  (data (i32.const 3000) "t/hero.png")
  (data (i32.const 3100) "t/wall.png")
  (data (i32.const 3200) "t/none.png")
  (data (i32.const 3300) "../x.png")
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

const SPRITE_T: &str =
    "(translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";

fn runtime(scene: &str, wasm: Vec<u8>) -> GameRuntime {
    let png = ymer_runtime::screenshot::encode_png(1, 1, &[0, 255, 0, 255]).unwrap();
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Tex", module: "game.wasm", start_scene: "s.scene",
            clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0))"#
            .to_vec(),
    );
    files.insert("s.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    files.insert("t/hero.png".to_string(), png.clone());
    files.insert("t/wall.png".to_string(), png);
    GameRuntime::load(Arc::new(Mem(files))).unwrap()
}

/// One probe entity, plus a sprite showing `texture` (only when `Some`).
fn scene(texture: Option<&str>) -> String {
    let sprite = texture.map_or(String::new(), |t| {
        format!(
            r#"(id: 2, components: {{"Sprite": (texture: "{t}", size: (1.0, 1.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0)), "Transform": {SPRITE_T}}}),"#
        )
    });
    format!(
        r#"(entities: [(id: 1, components: {{}}, dynamic: {{"Probe": {{"v": [0, 0, 0, 0]}}}}), {sprite}])"#
    )
}

fn probe(rt: &mut GameRuntime) -> Vec<u32> {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q.single(rt.world()).unwrap();
    match dc.get("Probe").and_then(|p| p.get("v")) {
        Some(DynamicValue::U32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    }
}

fn sprite_texture(rt: &mut GameRuntime) -> String {
    let mut q = rt.world_mut().query::<&Sprite>();
    q.single(rt.world()).unwrap().texture.clone()
}

fn store(off: u32, call: &str) -> String {
    format!("(i32.store (i32.add (local.get $a) (i32.const {off})) {call})")
}

#[test]
fn texture_id_gives_stable_handles_and_0_for_missing_or_invalid() {
    let body = [
        store(0, "(call $tex (i32.const 3000) (i32.const 10))"),
        store(4, "(call $tex (i32.const 3100) (i32.const 10))"),
        store(8, "(call $tex (i32.const 3200) (i32.const 10))"),
        store(
            12,
            "(i32.or (call $tex (i32.const 3300) (i32.const 8)) (call $tex (i32.const 3000) (i32.const 0)))",
        ),
    ]
    .join("\n");
    let wasm = module(
        r#"{"id":0,"name":"p","reads":["Probe"],"writes":["Probe"]}"#,
        &body,
        &[],
    );
    let mut rt = runtime(&scene(None), wasm);
    rt.step(0.016).unwrap();
    let first = probe(&mut rt);
    assert!(
        first[0] != 0 && first[1] != 0 && first[0] != first[1],
        "{first:?}"
    );
    assert_eq!(first[2], 0, "a missing file is the white texture");
    assert_eq!(first[3], 0, "an invalid or empty name is the white texture");
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt), first, "handles are stable between frames");
}

// SpriteTexture layout: texture_id u32 at 0; 4 bytes.

#[test]
fn writing_sprite_texture_changes_the_sprite_image_and_scenes_keep_the_name() {
    let wasm = module(
        r#"{"id":0,"name":"w","reads":["Sprite"],"writes":["SpriteTexture"]}"#,
        // Columns: Sprite (44 bytes), then SpriteTexture.
        &store(44, "(call $tex (i32.const 3100) (i32.const 10))"),
        &[],
    );
    let mut rt = runtime(&scene(Some("t/hero.png")), wasm);
    rt.step(0.016).unwrap();
    assert_eq!(sprite_texture(&mut rt), "t/wall.png");
    let saved = rt.save_scene();
    let text = ron::to_string(&saved).unwrap();
    assert!(text.contains("t/wall.png"), "{text}");
}

#[test]
fn reading_sprite_texture_gives_the_same_handle_as_texture_id() {
    // The module switches to t/wall.png only if the column equals texture_id("t/hero.png").
    let body = "(if (i32.eq (i32.load (local.get $a)) (call $tex (i32.const 3000) (i32.const 10)))
                  (then (i32.store (local.get $a) (call $tex (i32.const 3100) (i32.const 10)))))";
    let wasm = module(
        r#"{"id":0,"name":"r","reads":["SpriteTexture"],"writes":["SpriteTexture"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(&scene(Some("t/hero.png")), wasm);
    rt.step(0.016).unwrap();
    assert_eq!(sprite_texture(&mut rt), "t/wall.png");
}

#[test]
fn writing_0_gives_the_white_texture_and_an_unknown_handle_fails_the_system() {
    let wasm = module(
        r#"{"id":0,"name":"z","reads":["SpriteTexture"],"writes":["SpriteTexture"]}"#,
        "(i32.store (local.get $a) (i32.const 0))",
        &[],
    );
    let mut rt = runtime(&scene(Some("t/hero.png")), wasm);
    rt.step(0.016).unwrap();
    assert_eq!(sprite_texture(&mut rt), "");

    let wasm = module(
        r#"{"id":0,"name":"bad","reads":["SpriteTexture"],"writes":["SpriteTexture"]}"#,
        "(i32.store (local.get $a) (i32.const 999))",
        &[],
    );
    let mut rt = runtime(&scene(Some("t/hero.png")), wasm);
    let err = rt.step(0.016).unwrap_err();
    assert!(format!("{err:#}").contains("999"), "{err:#}");
    assert_eq!(sprite_texture(&mut rt), "t/hero.png");
}

#[test]
fn a_sprite_without_texture_reads_0_and_an_unregistered_scene_name_gets_a_handle() {
    // The scene's name was never passed to texture_id; reading still gives a usable handle.
    let body = "(if (i32.eqz (i32.load (local.get $a)))
                  (then (unreachable)))";
    let wasm = module(
        r#"{"id":0,"name":"r","reads":["SpriteTexture"],"writes":[]}"#,
        body,
        &[],
    );
    let mut rt = runtime(&scene(Some("t/hero.png")), wasm);
    rt.step(0.016).unwrap();
    let wasm = module(
        r#"{"id":0,"name":"r","reads":["SpriteTexture"],"writes":[]}"#,
        "(if (i32.ne (i32.load (local.get $a)) (i32.const 0)) (then (unreachable)))",
        &[],
    );
    let mut rt = runtime(&scene(Some("")), wasm);
    rt.step(0.016).unwrap();
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn sprite_bytes() -> Vec<u8> {
    let mut b = f32s(&[1.0, 1.0, 1.0, 1.0, 1.0, 1.0]);
    for v in [1u32, 1, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

#[test]
fn a_spawn_can_give_the_sprite_a_texture() {
    // texture_id is called from the system first (handle 1 for t/hero.png: first registered).
    let mut cmds = Vec::new();
    cmds.extend(1u32.to_le_bytes());
    cmds.extend(2u32.to_le_bytes());
    cmds.extend(2u32.to_le_bytes());
    cmds.extend(0x8000_0001u32.to_le_bytes()); // Sprite
    cmds.extend(sprite_bytes());
    cmds.extend(0x8000_0004u32.to_le_bytes()); // SpriteTexture
    cmds.extend(1u32.to_le_bytes());
    let body = store(0, "(call $tex (i32.const 3000) (i32.const 10))");
    let wasm = module(
        r#"{"id":0,"name":"s","reads":["Probe"],"writes":["Probe"]}"#,
        &body,
        &cmds,
    );
    let mut rt = runtime(&scene(None), wasm);
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], 1, "first handle is 1");
    assert_eq!(sprite_texture(&mut rt), "t/hero.png");
}

#[test]
fn sprite_texture_in_a_spawn_without_sprite_fails_the_system() {
    let mut cmds = Vec::new();
    cmds.extend(1u32.to_le_bytes());
    cmds.extend(2u32.to_le_bytes());
    cmds.extend(1u32.to_le_bytes());
    cmds.extend(0x8000_0004u32.to_le_bytes());
    cmds.extend(0u32.to_le_bytes());
    let wasm = module(
        r#"{"id":0,"name":"s","reads":["Probe"],"writes":[]}"#,
        "",
        &cmds,
    );
    let mut rt = runtime(&scene(None), wasm);
    let err = rt.step(0.016).unwrap_err();
    assert!(format!("{err:#}").contains("SpriteTexture"), "{err:#}");
}

#[test]
fn the_chosen_texture_is_drawn() {
    let wasm = module(
        r#"{"id":0,"name":"w","reads":["SpriteTexture"],"writes":["SpriteTexture"]}"#,
        "(i32.store (local.get $a) (call $tex (i32.const 3000) (i32.const 10)))",
        &[],
    );
    let cam = r#"(id: 9, components: {"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 2.0), "Transform": (translation: (0.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))}),"#;
    let s = scene(Some("")).replace("(entities: [", &format!("(entities: [{cam}"));
    let mut rt = runtime(&s, wasm);
    let before = rt.render_image(20, 20).get_pixel(10, 10).0;
    rt.step(0.016).unwrap();
    let after = rt.render_image(20, 20).get_pixel(10, 10).0;
    assert!(
        before[0] > 100 && before[2] > 100,
        "white before: {before:?}"
    );
    assert!(
        after[0] < 30 && after[1] > 100 && after[2] < 30,
        "green after: {after:?}"
    );
}
