//! ABI v2 host imports (`time_seconds`, `random_u32`, `key_down`, ...), exercised by
//! hand-written WAT modules that write what the host returned into their output row.

use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{GameModule, HostApi};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"u32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "time_seconds" (func $time (result f64)))
  (import "ymer" "delta_seconds" (func $delta (result f32)))
  (import "ymer" "random_u32" (func $rand (result i32)))
  (import "ymer" "key_down" (func $key_down (param i32) (result i32)))
  (import "ymer" "key_pressed" (func $key_pressed (param i32) (result i32)))
  (import "ymer" "mouse_position" (func $mouse_pos (param i32)))
  (import "ymer" "mouse_down" (func $mouse_down (param i32) (result i32)))"#;

/// The system edits its input row in place. `$a` is the address of the row's 12 u32 slots
/// (slot i at `$a + 4*i`). The output is the input blob plus a zero command count.
fn probe(imports: &str, body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  {imports}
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

/// Calls every import once and stores the results in slots 0..12.
const FULL_BODY: &str = r#"
    (f64.store (local.get $a) (call $time))
    (f32.store (i32.add (local.get $a) (i32.const 8)) (call $delta))
    (i32.store (i32.add (local.get $a) (i32.const 12)) (call $rand))
    (i32.store (i32.add (local.get $a) (i32.const 16)) (call $rand))
    (i32.store (i32.add (local.get $a) (i32.const 20)) (call $key_down (i32.const 1)))
    (i32.store (i32.add (local.get $a) (i32.const 24)) (call $key_pressed (i32.const 1)))
    (i32.store (i32.add (local.get $a) (i32.const 28)) (call $key_down (i32.const 2)))
    (i32.store (i32.add (local.get $a) (i32.const 32)) (call $mouse_down (i32.const 0)))
    (i32.store (i32.add (local.get $a) (i32.const 36)) (call $mouse_down (i32.const 1)))
    (call $mouse_pos (i32.add (local.get $a) (i32.const 40)))"#;

fn run(m: &mut GameModule) -> Vec<u8> {
    let rows = {
        let mut b = RowsBuilder::new();
        b.push(0, &[0u8; 48]).unwrap();
        b.finish()
    };
    let out = m.run_system(0, 0.016, &rows).unwrap();
    let parsed = parse_rows(&out.rows, 48).unwrap();
    parsed[0].1.to_vec()
}

fn u32_at(p: &[u8], slot: usize) -> u32 {
    u32::from_le_bytes(p[slot * 4..slot * 4 + 4].try_into().unwrap())
}
fn f32_at(p: &[u8], slot: usize) -> f32 {
    f32::from_le_bytes(p[slot * 4..slot * 4 + 4].try_into().unwrap())
}
fn f64_at(p: &[u8], slot: usize) -> f64 {
    f64::from_le_bytes(p[slot * 4..slot * 4 + 8].try_into().unwrap())
}

struct Mock {
    next: u32,
}

impl HostApi for Mock {
    fn time_seconds(&self) -> f64 {
        12.5
    }
    fn delta_seconds(&self) -> f32 {
        0.25
    }
    fn random_u32(&mut self) -> u32 {
        self.next += 1;
        self.next * 1000
    }
    fn key_down(&self, code: u32) -> bool {
        code == 1
    }
    fn key_pressed(&self, code: u32) -> bool {
        code == 1
    }
    fn mouse_position(&self) -> [f32; 2] {
        [3.5, -4.0]
    }
    fn mouse_down(&self, button: u32) -> bool {
        button == 1
    }
}

#[test]
fn without_a_host_every_import_returns_a_neutral_value() {
    let mut m = GameModule::load(&probe(IMPORTS, FULL_BODY)).unwrap();
    let p = run(&mut m);
    assert!(p.iter().all(|&b| b == 0), "expected all zero, got {p:?}");
}

#[test]
fn imports_forward_to_the_host() {
    let mut m = GameModule::load(&probe(IMPORTS, FULL_BODY)).unwrap();
    m.set_host(Box::new(Mock { next: 0 }));
    let p = run(&mut m);
    assert_eq!(f64_at(&p, 0), 12.5);
    assert_eq!(f32_at(&p, 2), 0.25);
    assert_eq!(u32_at(&p, 3), 1000);
    assert_eq!(u32_at(&p, 4), 2000);
    assert_eq!(u32_at(&p, 5), 1, "key_down(1)");
    assert_eq!(u32_at(&p, 6), 1, "key_pressed(1)");
    assert_eq!(u32_at(&p, 7), 0, "key_down(2)");
    assert_eq!(u32_at(&p, 8), 0, "mouse_down(0)");
    assert_eq!(u32_at(&p, 9), 1, "mouse_down(1)");
    assert_eq!(f32_at(&p, 10), 3.5);
    assert_eq!(f32_at(&p, 11), -4.0);
}

#[test]
fn a_module_importing_only_some_functions_loads() {
    let only_time = r#"(import "ymer" "time_seconds" (func $time (result f64)))"#;
    let body = "(f64.store (local.get $a) (call $time))";
    let mut m = GameModule::load(&probe(only_time, body)).unwrap();
    m.set_host(Box::new(Mock { next: 0 }));
    assert_eq!(f64_at(&run(&mut m), 0), 12.5);
}

#[test]
fn unknown_imports_are_still_rejected() {
    let bad = r#"(import "ymer" "format_disk" (func $f))"#;
    let err = GameModule::load(&probe(bad, "")).err().expect("must fail");
    assert!(format!("{err:#}").contains("format_disk"), "{err:#}");
}

#[test]
fn mouse_position_outside_memory_is_an_error_not_a_panic() {
    let body = "(call $mouse_pos (i32.const 0xFFFFFFF0))";
    let mut m = GameModule::load(&probe(IMPORTS, body)).unwrap();
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let err = m.run_system(0, 0.0, &b.finish()).unwrap_err();
    assert!(format!("{err:#}").contains("mouse_position"), "{err:#}");
}

#[test]
fn host_can_be_replaced_between_calls() {
    let mut m = GameModule::load(&probe(IMPORTS, FULL_BODY)).unwrap();
    m.set_host(Box::new(Mock { next: 0 }));
    assert_eq!(f64_at(&run(&mut m), 0), 12.5);
    m.set_host(Box::new(Mock { next: 10 }));
    assert_eq!(u32_at(&run(&mut m), 3), 11000);
}

// ------------------------------------------------------------ E-18: launch_arg, unix_seconds, platform

const E18_IMPORTS: &str = r#"
  (import "ymer" "launch_arg" (func $arg (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "unix_seconds" (func $unix (result i64)))
  (import "ymer" "platform" (func $platform (result i32)))"#;

/// Writes `bytes` at `addr` with one `i32.store8` per byte (the probe has no data segments).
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

struct Launch;

impl HostApi for Launch {
    fn launch_arg(&self, key: &str) -> Option<String> {
        match key {
            "level" => Some("forest-2".into()),
            "flag" => Some(String::new()),
            _ => None,
        }
    }
    fn unix_seconds(&self) -> u64 {
        1_765_000_000
    }
    fn platform(&self) -> u32 {
        ymer_script::PLATFORM_NATIVE
    }
}

/// Keys: 3000 "level" (5), 3010 "flag" (4), 3020 "nope" (4), 3030 "a b" (3, invalid),
/// 3040 "-x" (2, invalid). Values are read into 3100.
fn e18_body() -> String {
    [
        put_bytes(3000, b"level"),
        put_bytes(3010, b"flag"),
        put_bytes(3020, b"nope"),
        put_bytes(3030, b"a b"),
        put_bytes(3040, b"-x"),
        // slot 0: read "level" into 3100 (cap 64); slot 1: first byte; slot 2: size query;
        // slot 3: cap 3 (too small); slot 4: "flag" (empty value); slot 5: missing; slot 6:
        // invalid key; slot 7: key starting with '-'; slots 8-9: unix_seconds; slot 10: platform.
        "(i32.store (local.get $a) (call $arg (i32.const 3000) (i32.const 5) (i32.const 3100) (i32.const 64)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 4)) (i32.load8_u (i32.const 3100)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 8)) (call $arg (i32.const 3000) (i32.const 5) (i32.const 0) (i32.const 0)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 12)) (call $arg (i32.const 3000) (i32.const 5) (i32.const 3200) (i32.const 3)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 16)) (call $arg (i32.const 3010) (i32.const 4) (i32.const 3200) (i32.const 8)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 20)) (call $arg (i32.const 3020) (i32.const 4) (i32.const 3200) (i32.const 8)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 24)) (call $arg (i32.const 3030) (i32.const 3) (i32.const 3200) (i32.const 8)))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 28)) (call $arg (i32.const 3040) (i32.const 2) (i32.const 3200) (i32.const 8)))".into(),
        "(i64.store (i32.add (local.get $a) (i32.const 32)) (call $unix))".into(),
        "(i32.store (i32.add (local.get $a) (i32.const 40)) (call $platform))".into(),
    ]
    .join("\n")
}

#[test]
fn launch_arg_unix_seconds_and_platform_forward_to_the_host() {
    let mut m = GameModule::load(&probe(E18_IMPORTS, &e18_body())).unwrap();
    m.set_host(Box::new(Launch));
    let p = run(&mut m);
    let i = |slot| u32_at(&p, slot) as i32;
    assert_eq!(i(0), 8, "len of forest-2");
    assert_eq!(i(1), i32::from(b'f'));
    assert_eq!(i(2), 8, "size query");
    assert_eq!(i(3), -2, "cap too small");
    assert_eq!(i(4), 0, "a flag without a value is an empty value");
    assert_eq!(i(5), -1, "missing key");
    assert_eq!(i(6), -3, "invalid key");
    assert_eq!(i(7), -3, "a key may not start with '-'");
    let unix = u64::from_le_bytes(p[32..40].try_into().unwrap());
    assert_eq!(unix, 1_765_000_000);
    assert_eq!(u32_at(&p, 10), ymer_script::PLATFORM_NATIVE);
}

#[test]
fn e18_imports_without_a_host_are_neutral() {
    let mut m = GameModule::load(&probe(E18_IMPORTS, &e18_body())).unwrap();
    let p = run(&mut m);
    assert_eq!(u32_at(&p, 0) as i32, -1, "no launch args");
    assert_eq!(u64::from_le_bytes(p[32..40].try_into().unwrap()), 0);
    assert_eq!(u32_at(&p, 10), ymer_script::PLATFORM_UNKNOWN);
}

#[test]
fn launch_arg_key_outside_memory_traps() {
    let body =
        "(drop (call $arg (i32.const 0xFFFFFFF0) (i32.const 8) (i32.const 0) (i32.const 0)))";
    let mut m = GameModule::load(&probe(E18_IMPORTS, body)).unwrap();
    m.set_host(Box::new(Launch));
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let err = m.run_system(0, 0.0, &b.finish()).unwrap_err();
    assert!(format!("{err:#}").contains("launch_arg"), "{err:#}");
}

// ------------------------------------------------------------ E-14: mouse and pointer

const E14_IMPORTS: &str = r#"
  (import "ymer" "mouse_pressed" (func $mp (param i32) (result i32)))
  (import "ymer" "mouse_wheel" (func $wheel (param i32)))
  (import "ymer" "ui_has_pointer" (func $uip (result i32)))
  (import "ymer" "screen_to_world" (func $s2w (param f32 f32 i32) (result i32)))"#;

/// Slots: 0 mouse_pressed(0), 1 mouse_pressed(1), 2-3 mouse_wheel, 4 ui_has_pointer,
/// 5 screen_to_world(10, 20) result, 6-8 the point, 9 screen_to_world(-1, -1) result.
const E14_BODY: &str = r#"
    (i32.store (local.get $a) (call $mp (i32.const 0)))
    (i32.store (i32.add (local.get $a) (i32.const 4)) (call $mp (i32.const 1)))
    (call $wheel (i32.add (local.get $a) (i32.const 8)))
    (i32.store (i32.add (local.get $a) (i32.const 16)) (call $uip))
    (i32.store (i32.add (local.get $a) (i32.const 20))
      (call $s2w (f32.const 10) (f32.const 20) (i32.add (local.get $a) (i32.const 24))))
    (i32.store (i32.add (local.get $a) (i32.const 36))
      (call $s2w (f32.const -1) (f32.const -1) (i32.add (local.get $a) (i32.const 40))))"#;

struct Pointer;

impl HostApi for Pointer {
    fn mouse_pressed(&self, button: u32) -> bool {
        button == 1
    }
    fn mouse_wheel(&self) -> [f32; 2] {
        [0.5, -2.0]
    }
    fn ui_has_pointer(&self) -> bool {
        true
    }
    fn screen_to_world(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        (x >= 0.0).then_some([x * 2.0, y * 2.0, 0.0])
    }
}

#[test]
fn mouse_and_pointer_imports_forward_to_the_host() {
    let mut m = GameModule::load(&probe(E14_IMPORTS, E14_BODY)).unwrap();
    m.set_host(Box::new(Pointer));
    let p = run(&mut m);
    assert_eq!((u32_at(&p, 0), u32_at(&p, 1)), (0, 1), "mouse_pressed");
    assert_eq!((f32_at(&p, 2), f32_at(&p, 3)), (0.5, -2.0), "mouse_wheel");
    assert_eq!(u32_at(&p, 4), 1, "ui_has_pointer");
    assert_eq!(u32_at(&p, 5), 1, "screen_to_world answered");
    assert_eq!(
        (f32_at(&p, 6), f32_at(&p, 7), f32_at(&p, 8)),
        (20.0, 40.0, 0.0)
    );
    assert_eq!(u32_at(&p, 9), 0, "no answer: nothing written");
    assert_eq!(u32_at(&p, 10), 0);
}

#[test]
fn mouse_and_pointer_imports_without_a_host_are_neutral() {
    let mut m = GameModule::load(&probe(E14_IMPORTS, E14_BODY)).unwrap();
    let p = run(&mut m);
    assert!(p.iter().all(|&b| b == 0), "expected all zero, got {p:?}");
}

#[test]
fn mouse_wheel_and_screen_to_world_outside_memory_trap() {
    for body in [
        "(call $wheel (i32.const 0xFFFFFFF0))",
        "(drop (call $s2w (f32.const 1) (f32.const 1) (i32.const 0xFFFFFFF0)))",
    ] {
        let mut m = GameModule::load(&probe(E14_IMPORTS, body)).unwrap();
        m.set_host(Box::new(Pointer));
        let mut b = RowsBuilder::new();
        b.push(0, &[0u8; 48]).unwrap();
        let err = m.run_system(0, 0.0, &b.finish()).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains("mouse_wheel") || err.contains("screen_to_world"),
            "{err}"
        );
    }
}

// ------------------------------------------------------------ E-13: text_input

const E13_IMPORTS: &str =
    r#"(import "ymer" "text_input" (func $text (param i32 i32) (result i32)))"#;

/// Slots: 0 text_input into 3000 (cap 64), 1-2 the first two bytes, 3 size query, 4 cap 1.
const E13_BODY: &str = r#"
    (i32.store (local.get $a) (call $text (i32.const 3000) (i32.const 64)))
    (i32.store (i32.add (local.get $a) (i32.const 4)) (i32.load8_u (i32.const 3000)))
    (i32.store (i32.add (local.get $a) (i32.const 8)) (i32.load8_u (i32.const 3001)))
    (i32.store (i32.add (local.get $a) (i32.const 12)) (call $text (i32.const 0) (i32.const 0)))
    (i32.store (i32.add (local.get $a) (i32.const 16)) (call $text (i32.const 3100) (i32.const 1)))"#;

struct Typed;

impl HostApi for Typed {
    fn text_input(&self) -> String {
        "åb".into()
    }
}

#[test]
fn text_input_copies_the_typed_text() {
    let mut m = GameModule::load(&probe(E13_IMPORTS, E13_BODY)).unwrap();
    m.set_host(Box::new(Typed));
    let p = run(&mut m);
    assert_eq!(u32_at(&p, 0), 3, "å is two bytes");
    assert_eq!([u32_at(&p, 1), u32_at(&p, 2)], [0xC3, 0xA5]);
    assert_eq!(u32_at(&p, 3), 3, "size query");
    assert_eq!(u32_at(&p, 4) as i32, -2, "cap too small");

    let mut m = GameModule::load(&probe(E13_IMPORTS, E13_BODY)).unwrap();
    assert_eq!(u32_at(&run(&mut m), 0), 0, "nothing typed without a host");
}

// ------------------------------------------------------------ E-10: scene control

const E10_IMPORTS: &str = r#"
  (import "ymer" "scene_load" (func $load (param i32 i32) (result i32)))
  (import "ymer" "scene_save" (func $save (param i32 i32) (result i32)))
  (import "ymer" "scene_spawn" (func $spawn (param i32 i32 i32) (result i32)))
  (import "ymer" "scene_current" (func $current (param i32 i32) (result i32)))"#;

#[derive(Default)]
struct Scenes {
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl HostApi for Scenes {
    fn scene_load(&mut self, path: &ymer_script::ScenePath) -> i32 {
        self.calls.lock().unwrap().push(format!("load {path:?}"));
        0
    }
    fn scene_save(&mut self, path: &ymer_script::ScenePath) -> i32 {
        self.calls.lock().unwrap().push(format!("save {path:?}"));
        0
    }
    fn scene_spawn(&mut self, path: &ymer_script::ScenePath, parent: u32) -> u32 {
        self.calls
            .lock()
            .unwrap()
            .push(format!("spawn {path:?} {parent}"));
        7
    }
    fn scene_current(&self) -> String {
        "scenes/a.scene".into()
    }
}

/// Strings: 3000 "a/b.scene" (9), 3020 "storage:s1" (10), 3040 "../x" (4), 3060 "storage:a b" (11).
fn e10_body(calls: &[&str]) -> String {
    let mut body = vec![
        put_bytes(3000, b"a/b.scene"),
        put_bytes(3020, b"storage:s1"),
        put_bytes(3040, b"../x"),
        put_bytes(3060, b"storage:a b"),
    ];
    for (i, call) in calls.iter().enumerate() {
        body.push(format!(
            "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
            i * 4
        ));
    }
    body.join("\n")
}

const E10_CALLS: &[&str] = &[
    "(call $load (i32.const 3000) (i32.const 9))",
    "(call $load (i32.const 3020) (i32.const 10))",
    "(call $load (i32.const 3040) (i32.const 4))",
    "(call $save (i32.const 3020) (i32.const 10))",
    "(call $save (i32.const 3060) (i32.const 11))",
    "(call $spawn (i32.const 3000) (i32.const 9) (i32.const 5))",
    "(call $spawn (i32.const 3040) (i32.const 4) (i32.const 0))",
    "(call $current (i32.const 3100) (i32.const 64))",
];

#[test]
fn scene_imports_check_the_path_and_forward_to_the_host() {
    let mut m = GameModule::load(&probe(E10_IMPORTS, &e10_body(E10_CALLS))).unwrap();
    let host = Scenes::default();
    let calls = std::sync::Arc::clone(&host.calls);
    m.set_host(Box::new(host));
    let p = run(&mut m);
    let i = |slot| u32_at(&p, slot) as i32;
    assert_eq!([i(0), i(1), i(2)], [0, 0, -3]);
    assert_eq!(
        [i(3), i(4)],
        [0, -3],
        "a storage key with a space is invalid"
    );
    assert_eq!([i(5), i(6)], [7, 0]);
    assert_eq!(i(7), 14);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            r#"load Asset("a/b.scene")"#,
            r#"load Storage("s1")"#,
            r#"save Storage("s1")"#,
            r#"spawn Asset("a/b.scene") 5"#,
        ]
    );
}

#[test]
fn scene_imports_without_a_host_refuse() {
    let mut m = GameModule::load(&probe(E10_IMPORTS, &e10_body(E10_CALLS))).unwrap();
    let p = run(&mut m);
    let i = |slot| u32_at(&p, slot) as i32;
    assert_eq!([i(0), i(1), i(3), i(5), i(7)], [-6, -6, -6, 0, 0]);
    assert_eq!(ymer_script::ScenePath::parse("storage:"), None);
    assert_eq!(
        ymer_script::ScenePath::parse("levels/1.scene"),
        Some(ymer_script::ScenePath::Asset("levels/1.scene".into()))
    );
}
