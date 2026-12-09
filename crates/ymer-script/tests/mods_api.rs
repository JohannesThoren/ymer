//! E-17 host imports (`mods_list`, `mods_digest`, `mods_set_enabled`), exercised by
//! hand-written WAT modules that write what the host returned into their output row.

use std::sync::{Arc, Mutex};

use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{EMPTY_MODS_DIGEST, GameModule, HostApi};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"u32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "mods_list" (func $list (param i32 i32) (result i32)))
  (import "ymer" "mods_digest" (func $digest (param i32) (result i32)))
  (import "ymer" "mods_set_enabled" (func $set (param i32 i32 i32) (result i32)))"#;

fn probe(body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  {IMPORTS}
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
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

fn body(strings: &[(u32, &[u8])], calls: &[&str]) -> String {
    let mut out: Vec<String> = strings.iter().map(|(a, s)| put_bytes(*a, s)).collect();
    for (i, call) in calls.iter().enumerate() {
        out.push(format!(
            "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
            i * 4
        ));
    }
    out.join("\n")
}

/// Runs the probe; the 12 slots as i32 and a copy of the module's memory at `peek` (64 bytes).
fn run(m: &mut GameModule) -> anyhow::Result<Vec<i32>> {
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let out = m.run_system(0, 0.016, &b.finish())?;
    let parsed = parse_rows(&out.rows, 48).unwrap();
    Ok(parsed[0]
        .1
        .chunks(4)
        .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

const LIST: &str = r#"[{"id":"a","version":"1","digest":"00","active":true,"enabled":true}]"#;

#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
}

impl HostApi for Fake {
    fn mods_list(&self) -> String {
        LIST.to_string()
    }
    fn mods_digest(&self) -> (u32, [u8; 32]) {
        (2, [7; 32])
    }
    fn mods_set_enabled(&mut self, id: &str, on: bool) -> i32 {
        self.calls.lock().unwrap().push(format!("{id} {on}"));
        if id == "known" { 0 } else { -1 }
    }
}

#[test]
fn mods_imports_forward_to_the_host() {
    // 3000 "known", 3010 "other", 3020 "Bad id" (invalid), 3100 list out, 3400 digest out.
    let b = body(
        &[(3000, b"known"), (3010, b"other"), (3020, b"Bad id")],
        &[
            "(call $list (i32.const 3100) (i32.const 256))",
            "(call $list (i32.const 0) (i32.const 0))",
            "(call $list (i32.const 3100) (i32.const 4))",
            "(i32.load8_u (i32.const 3100))",
            "(call $digest (i32.const 3400))",
            "(i32.load8_u (i32.const 3431))",
            "(call $set (i32.const 3000) (i32.const 5) (i32.const 1))",
            "(call $set (i32.const 3000) (i32.const 5) (i32.const 0))",
            "(call $set (i32.const 3010) (i32.const 5) (i32.const 7))",
            "(call $set (i32.const 3020) (i32.const 6) (i32.const 1))",
            "(call $set (i32.const 3000) (i32.const 0) (i32.const 1))",
            "(call $set (i32.const 3000) (i32.const 200) (i32.const 1))",
        ],
    );
    let mut m = GameModule::load(&probe(&b)).unwrap();
    let fake = Fake::default();
    m.set_host(Box::new(fake.clone()));
    let v = run(&mut m).unwrap();
    assert_eq!(v[0], LIST.len() as i32, "mods_list length");
    assert_eq!(v[1], LIST.len() as i32, "size query");
    assert_eq!(v[2], -2, "too small");
    assert_eq!(v[3], i32::from(b'['));
    assert_eq!(v[4], 2, "mods_digest returns the number of active mods");
    assert_eq!(v[5], 7, "the last digest byte");
    assert_eq!(&v[6..9], &[0, 0, -1]);
    assert_eq!(&v[9..12], &[-3, -3, -3], "invalid, empty and too long ids");
    assert_eq!(
        *fake.calls.lock().unwrap(),
        vec!["known true", "known false", "other true"],
        "invalid ids never reach the host"
    );
}

#[test]
fn mods_imports_without_a_host_are_neutral() {
    let b = body(
        &[(3000, b"known")],
        &[
            "(call $list (i32.const 3100) (i32.const 256))",
            "(i32.load8_u (i32.const 3101))",
            "(call $digest (i32.const 3400))",
            "(i32.load8_u (i32.const 3400))",
            "(call $set (i32.const 3000) (i32.const 5) (i32.const 1))",
        ],
    );
    let mut m = GameModule::load(&probe(&b)).unwrap();
    let v = run(&mut m).unwrap();
    assert_eq!(v[0], 2, "an empty JSON list");
    assert_eq!(v[1], i32::from(b']'));
    assert_eq!(v[2], 0, "no active mods");
    assert_eq!(v[3], i32::from(EMPTY_MODS_DIGEST[0]), "SHA-256 of nothing");
    assert_eq!(v[4], -6, "no host to store the choice");
}

#[test]
fn mods_digest_outside_memory_traps() {
    let b = body(&[], &["(call $digest (i32.const 131060))"]);
    let mut m = GameModule::load(&probe(&b)).unwrap();
    m.set_host(Box::new(Fake::default()));
    let err = run(&mut m).unwrap_err();
    assert!(format!("{err:#}").contains("mods_digest"), "{err:#}");
}
