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
