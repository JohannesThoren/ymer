//! ABI v2 host imports through `GameRuntime`: the module sees the game's `Input`,
//! `Time` and a seeded PRNG. The module is hand-written WAT that copies what the
//! host returns into the fields of one entity's `Probe` component.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::{AssetSource, Input, Time};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{DynamicComponent, DynamicValue};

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
    name: "Host",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const SCENE: &str = r#"(entities: [
  (id: 0, components: {}, dynamic: {"Probe": {"a": 0, "b": 0, "c": 0, "d": 0}}),
])"#;

const DESC: &str = r#"{"components":[{"name":"Probe","fields":[
 {"name":"a","type":"u32"},{"name":"b","type":"u32"},{"name":"c","type":"u32"},{"name":"d","type":"u32"}],
 "default":{"a":0,"b":0,"c":0,"d":0}}],
 "systems":[{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// `body` runs once per row with `$a` = address of the row's payload (fields a, b, c, d).
/// Rows are 20 bytes: id + four u32. Output: the edited input blob + zero commands.
fn module(body: &str) -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (import "ymer" "time_seconds" (func $time (result f64)))
  (import "ymer" "delta_seconds" (func $delta (result f32)))
  (import "ymer" "random_u32" (func $rand (result i32)))
  (import "ymer" "key_down" (func $key_down (param i32) (result i32)))
  (import "ymer" "key_pressed" (func $key_pressed (param i32) (result i32)))
  (import "ymer" "mouse_position" (func $mouse_pos (param i32)))
  (import "ymer" "mouse_down" (func $mouse_down (param i32) (result i32)))
  (import "ymer" "launch_arg" (func $arg (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "unix_seconds" (func $unix (result i64)))
  (import "ymer" "platform" (func $platform (result i32)))
  (import "ymer" "mouse_pressed" (func $mp (param i32) (result i32)))
  (import "ymer" "mouse_wheel" (func $wheel (param i32)))
  (import "ymer" "ui_has_pointer" (func $uip (result i32)))
  (import "ymer" "screen_to_world" (func $s2w (param f32 f32 i32) (result i32)))
  (import "ymer" "text_input" (func $text (param i32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json_esc}")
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
    (local $a i32)
    (local.set $a (i32.add (local.get $ptr) (i32.const 8)))
    {body}
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn runtime(wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), SCENE.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

/// The Probe fields a, b, c, d of the only entity.
fn probe(rt: &mut GameRuntime) -> [u32; 4] {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q.iter(rt.world()).next().expect("one entity");
    let fields = dc.get("Probe").expect("Probe");
    let get = |n: &str| match fields.get(n) {
        Some(DynamicValue::U32(v)) => *v,
        other => panic!("{n}: {other:?}"),
    };
    [get("a"), get("b"), get("c"), get("d")]
}

fn store(field: u32, expr: &str) -> String {
    format!(
        "(i32.store (i32.add (local.get $a) (i32.const {})) {expr})",
        field * 4
    )
}

#[test]
fn key_down_follows_the_input_resource() {
    // a = key_down(W = 23), b = key_down(Shift = 53), c = key_pressed(W), d = key_down(Space = 50)
    let body = [
        store(0, "(call $key_down (i32.const 23))"),
        store(1, "(call $key_down (i32.const 53))"),
        store(2, "(call $key_pressed (i32.const 23))"),
        store(3, "(call $key_down (i32.const 50))"),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt), [0, 0, 0, 0]);

    {
        let mut input = rt.world_mut().resource_mut::<Input>();
        input.press("KeyW");
        input.press("ShiftRight");
    }
    rt.step(0.016).unwrap();
    assert_eq!(
        probe(&mut rt),
        [1, 1, 1, 0],
        "W down and just pressed, right shift counts as Shift"
    );

    rt.world_mut().resource_mut::<Input>().end_frame();
    rt.step(0.016).unwrap();
    assert_eq!(
        probe(&mut rt),
        [1, 1, 0, 0],
        "still down, no longer just pressed"
    );
}

#[test]
fn random_u32_is_deterministic_per_seed() {
    let body = [store(0, "(call $rand)"), store(1, "(call $rand)")].join("\n");
    let seq = |seed: u64| {
        let mut rt = runtime(module(&body));
        rt.set_seed(seed);
        let mut out = Vec::new();
        for _ in 0..3 {
            rt.step(0.016).unwrap();
            let p = probe(&mut rt);
            out.extend([p[0], p[1]]);
        }
        out
    };
    let a = seq(42);
    assert_eq!(a, seq(42), "same seed, same numbers");
    assert_ne!(a, seq(43), "different seed, different numbers");
    let mut distinct = a.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        a.len(),
        "numbers keep changing between calls and frames"
    );
}

#[test]
fn time_and_delta_come_from_time_resource_and_step() {
    // a = time_seconds as f32 bits, b = delta_seconds bits
    let body = [
        store(0, "(i32.reinterpret_f32 (f32.demote_f64 (call $time)))"),
        store(1, "(i32.reinterpret_f32 (call $delta))"),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    rt.world_mut()
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(2500));
    // `step` advances `Time` itself (the module sees the time after this frame's advance).
    rt.step(0.25).unwrap();
    let p = probe(&mut rt);
    assert_eq!(f32::from_bits(p[0]), 2.75);
    assert_eq!(f32::from_bits(p[1]), 0.25);
    assert_eq!(rt.world().resource::<Time>().elapsed_seconds(), 2.75);
}

#[test]
fn mouse_position_and_buttons_come_from_input() {
    let body = [
        "(call $mouse_pos (local.get $a))".to_string(),
        store(2, "(call $mouse_down (i32.const 1))"),
        store(3, "(call $mouse_down (i32.const 0))"),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    {
        let mut input = rt.world_mut().resource_mut::<Input>();
        input.set_mouse_position(ymer_core::Vec2::new(320.5, 200.0));
        input.press_mouse("Right");
    }
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(f32::from_bits(p[0]), 320.5);
    assert_eq!(f32::from_bits(p[1]), 200.0);
    assert_eq!((p[2], p[3]), (1, 0));
}

#[test]
fn unknown_key_code_is_never_down() {
    let body = store(0, "(call $key_down (i32.const 9999))");
    let mut rt = runtime(module(&body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], 0);
}

/// Writes `bytes` at `addr` with one `i32.store8` per byte.
fn put_bytes(addr: u32, bytes: &[u8]) -> String {
    bytes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            format!(
                "(i32.store8 (i32.const {}) (i32.const {b}))",
                addr + i as u32
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn launch_args_unix_seconds_and_platform_reach_the_module() {
    use ymer_runtime::launch::LaunchArgs;
    // a = launch_arg("level") length, b = its first byte, c = unix_seconds (low 32 bits),
    // d = platform.
    let body = [
        put_bytes(3000, b"level"),
        store(
            0,
            "(call $arg (i32.const 3000) (i32.const 5) (i32.const 3100) (i32.const 64))",
        ),
        store(1, "(i32.load8_u (i32.const 3100))"),
        store(2, "(i32.wrap_i64 (call $unix))"),
        store(3, "(call $platform)"),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0] as i32, -1, "no launch args by default");

    let mut args = LaunchArgs::default();
    args.set("level", "forest-2").unwrap();
    rt.set_launch_args(args);
    assert_eq!(rt.launch_args().get("level"), Some("forest-2"));
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    rt.step(0.016).unwrap();
    let after = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let p = probe(&mut rt);
    assert_eq!(p[0], 8);
    assert_eq!(p[1], u32::from(b'f'));
    assert!(
        (before as u32..=after as u32).contains(&p[2]),
        "unix_seconds {} not in {before}..={after}",
        p[2]
    );
    assert_eq!(p[3], ymer_script::PLATFORM_NATIVE);
}

#[test]
fn mouse_pressed_wheel_and_ui_pointer_come_from_the_frame() {
    // a = mouse_pressed(Right), b = ui_has_pointer, c and d = mouse_wheel x and y.
    let body = [
        store(0, "(call $mp (i32.const 1))"),
        store(1, "(call $uip)"),
        "(call $wheel (i32.add (local.get $a) (i32.const 8)))".to_string(),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    rt.step(0.016).unwrap();
    assert_eq!(
        probe(&mut rt),
        [0, 0, 0, 0],
        "headless: nothing pressed, no UI"
    );

    {
        let mut input = rt.world_mut().resource_mut::<Input>();
        input.press_mouse("Right");
        input.add_wheel(ymer_core::Vec2::new(0.5, -1.0));
        input.add_wheel(ymer_core::Vec2::new(0.0, -2.0));
    }
    rt.world_mut()
        .insert_resource(ymer_runtime::doc_host::DocumentFocus {
            pointer_over: true,
            keyboard_captured: false,
        });
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!((p[0], p[1]), (1, 1));
    assert_eq!(
        (f32::from_bits(p[2]), f32::from_bits(p[3])),
        (0.5, -3.0),
        "summed"
    );

    rt.world_mut().resource_mut::<Input>().end_frame();
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(p[0], 0, "only the frame it went down");
    assert_eq!(
        (f32::from_bits(p[2]), f32::from_bits(p[3])),
        (0.0, 0.0),
        "wheel cleared"
    );
}

/// a = screen_to_world(150, 25) result, b, c, d = the point.
fn screen_to_world_body() -> String {
    [store(
        0,
        "(call $s2w (f32.const 150) (f32.const 25) (i32.add (local.get $a) (i32.const 4)))",
    )]
    .join("\n")
}

fn point(p: [u32; 4]) -> [f32; 3] {
    [
        f32::from_bits(p[1]),
        f32::from_bits(p[2]),
        f32::from_bits(p[3]),
    ]
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

#[test]
fn screen_to_world_goes_through_the_active_camera() {
    use ymer_core::{Camera, GlobalTransform, Screen, Transform};
    let mut rt = runtime(module(&screen_to_world_body()));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], 0, "no camera and no screen");

    rt.world_mut().insert_resource(Screen {
        size: ymer_core::Vec2::new(200.0, 100.0),
    });
    // An orthographic camera 10 units high at (10, 5, 10) under a parent at (1, 0, 0); the
    // GlobalTransform is stale on purpose: the Transform chain counts.
    let parent = rt
        .world_mut()
        .spawn((
            Transform::from_xyz(1.0, 0.0, 0.0),
            GlobalTransform::default(),
        ))
        .id();
    rt.world_mut().spawn((
        Transform::from_xyz(9.0, 5.0, 10.0),
        GlobalTransform::default(),
        Camera::orthographic_2d(10.0),
        bevy_ecs::prelude::ChildOf(parent),
    ));
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(p[0], 1);
    // Pixel (150, 25) of 200 x 100 is NDC (0.5, 0.5); half height 5, half width 10.
    assert!(close(point(p), [15.0, 7.5, 0.0]), "{:?}", point(p));

    // A perspective camera with higher priority wins: 90 degrees at z = 10, aspect 2.
    rt.world_mut().spawn((
        Transform::from_xyz(0.0, 0.0, 10.0),
        GlobalTransform::default(),
        Camera {
            fov_y_radians: std::f32::consts::FRAC_PI_2,
            priority: 1,
            ..Camera::default()
        },
    ));
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(p[0], 1);
    assert!(close(point(p), [10.0, 5.0, 0.0]), "{:?}", point(p));
}

#[test]
fn text_input_is_the_text_typed_this_frame_unless_a_ui_field_has_focus() {
    // a = text_input length (into 3000), b = first byte, c = key_pressed(Backspace = 55),
    // d = key_pressed(F5 = 64).
    let body = [
        store(0, "(call $text (i32.const 3000) (i32.const 64))"),
        store(1, "(i32.load8_u (i32.const 3000))"),
        store(2, "(call $key_pressed (i32.const 55))"),
        store(3, "(call $key_pressed (i32.const 64))"),
    ]
    .join("\n");
    let mut rt = runtime(module(&body));
    {
        let mut input = rt.world_mut().resource_mut::<Input>();
        input.push_text("hå");
        input.press("Backspace");
        input.press("F5");
    }
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt), [3, u32::from(b'h'), 1, 1]);

    rt.world_mut().resource_mut::<Input>().end_frame();
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], 0, "cleared by end_frame");

    // While a UI text field has the keyboard the typed text is the field's.
    rt.world_mut().resource_mut::<Input>().push_text("x");
    rt.world_mut()
        .insert_resource(ymer_runtime::doc_host::DocumentFocus {
            pointer_over: false,
            keyboard_captured: true,
        });
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], 0);
}
