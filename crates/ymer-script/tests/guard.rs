//! Resource guards on the host imports: lengths are checked before bytes are copied, copies
//! cost fuel, the log is bounded per call, and the store refuses extra memories and huge
//! tables. All with hand-written WAT.

use ymer_script::rows::RowsBuilder;
use ymer_script::{GameModule, Limits};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"u32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (import "ymer" "storage_write" (func $sw (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "storage_read" (func $sr (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "storage_remove" (func $rm (param i32 i32) (result i32)))"#;

fn module(extra: &str, pages: u32, body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  {IMPORTS}
  (memory (export "memory") {pages})
  {extra}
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
    (local $a i32) (local $i i32)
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

fn run(m: &mut GameModule) -> anyhow::Result<Vec<u8>> {
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let out = m.run_system(0, 0.0, &b.finish())?;
    let rows = ymer_script::rows::parse_rows(&out.rows, 48).unwrap();
    Ok(rows[0].1.to_vec())
}

fn slot(p: &[u8], i: usize) -> i32 {
    i32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap())
}

#[test]
fn an_enormous_key_length_is_refused_with_minus_3_before_any_copy() {
    // 256 MiB key length: used to trap as "outside memory" after trying to copy.
    let body = r#"
      (i32.store (local.get $a) (call $sw (i32.const 2000) (i32.const 0x10000000) (i32.const 2000) (i32.const 1)))
      (i32.store (i32.add (local.get $a) (i32.const 4)) (call $sr (i32.const 2000) (i32.const 129) (i32.const 3000) (i32.const 4)))
      (i32.store (i32.add (local.get $a) (i32.const 8)) (call $rm (i32.const 2000) (i32.const 0xFFFFFFFF)))"#;
    let mut m = GameModule::load(&module("", 2, body)).unwrap();
    let p = run(&mut m).unwrap();
    assert_eq!((slot(&p, 0), slot(&p, 1), slot(&p, 2)), (-3, -3, -3));
}

#[test]
fn an_oversized_value_length_is_refused_with_minus_4_before_any_copy() {
    // 2 MiB value in a 4 MiB memory (a copy would succeed), and 256 MiB (it would trap).
    let body = r#"
      (i32.store (local.get $a) (call $sw (i32.const 2000) (i32.const 1) (i32.const 8192) (i32.const 0x200000)))
      (i32.store (i32.add (local.get $a) (i32.const 4)) (call $sw (i32.const 2000) (i32.const 1) (i32.const 8192) (i32.const 0x10000000)))"#;
    let mut m = GameModule::load(&module("", 64, body)).unwrap();
    let p = run(&mut m).unwrap();
    assert_eq!((slot(&p, 0), slot(&p, 1)), (-4, -4));
}

#[test]
fn copying_bytes_costs_fuel() {
    // A 1 MiB value (the legal maximum) costs more than this call's whole budget.
    let body =
        r#"(drop (call $sw (i32.const 2000) (i32.const 1) (i32.const 8192) (i32.const 0x100000)))"#;
    let limits = Limits {
        fuel: 200_000,
        ..Limits::default()
    };
    let mut m = GameModule::load_with_limits(&module("", 64, body), limits).unwrap();
    let err = run(&mut m).unwrap_err();
    assert!(format!("{err:#}").contains("bränslet"), "{err:#}");
}

#[test]
fn log_entries_per_call_are_capped_and_the_drop_is_reported() {
    let body = r#"
      (local.set $i (i32.const 0))
      (block $done (loop $l
        (br_if $done (i32.ge_u (local.get $i) (i32.const 5000)))
        (call $log (i32.const 2) (i32.const 1024) (i32.const 4))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))"#;
    let mut m = GameModule::load(&module("", 2, body)).unwrap();
    run(&mut m).unwrap();
    let logs = m.take_logs();
    assert!(logs.len() <= 1001, "{} entries", logs.len());
    let last = logs.last().unwrap();
    assert!(last.text.contains("4000"), "{last:?}");
    // A new call starts with an empty budget again.
    run(&mut m).unwrap();
    assert!(m.take_logs().len() <= 1001);
}

#[test]
fn a_second_memory_is_refused_at_load() {
    let err = GameModule::load(&module(r#"(memory 1)"#, 2, ""))
        .err()
        .expect("must fail");
    let msg = format!("{err:#}");
    eprintln!("{msg}");
    assert!(msg.to_lowercase().contains("memor"), "{msg}");
}

#[test]
fn a_huge_table_is_refused_at_load() {
    let err = GameModule::load(&module("(table 100000000 funcref)", 2, ""))
        .err()
        .expect("must fail");
    let msg = format!("{err:#}");
    eprintln!("{msg}");
    assert!(
        msg.to_lowercase().contains("table") || msg.to_lowercase().contains("limit"),
        "{msg}"
    );
}

#[test]
fn a_system_that_returns_zero_is_a_clear_failure_and_dealloc_never_sees_a_null_block() {
    // The guest returns 0 after failing; its dealloc traps on a null pointer, like a
    // `Box::from_raw(null)` would be UB. The error must name the system, not blame dealloc.
    let wat = String::from_utf8(module("", 2, "")).unwrap();
    let wat = wat
        .replace(
            r#"(func (export "dealloc") (param i32 i32))"#,
            r#"(func (export "dealloc") (param $p i32) (param i32) (if (i32.eqz (local.get $p)) (then unreachable)))"#,
        )
        .replace(
            "(i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))\n            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))",
            "(i64.const 0)))",
        );
    assert!(wat.contains("(i64.const 0)))"));
    let mut m = GameModule::load(wat.as_bytes()).unwrap();
    let err = run(&mut m).unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("probe") && msg.contains("failed"), "{msg}");
    assert!(!msg.contains("dealloc"), "{msg}");
}
