//! E-2: read-only file access for modules (`asset_read`, `asset_exists`, `asset_list`).
//! Hand-written WAT against a test `HostApi`; return codes, path rules, limits and fuel.

use std::collections::BTreeMap;

use ymer_script::rows::RowsBuilder;
use ymer_script::{GameModule, HostApi, Limits, valid_asset_path};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"i32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "asset_read" (func $ar (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "asset_exists" (func $ae (param i32 i32) (result i32)))
  (import "ymer" "asset_list" (func $al (param i32 i32 i32 i32) (result i32)))"#;

/// Strings at fixed addresses: 2000 "data/a.txt" (10), 2100 "data/" (5), 2200 "../x" (4),
/// 2300 "nope.txt" (8), 2400 "a\b" (3), 2500 "c:x" (3), 2600 "/abs" (4), 2700 "data//a" (7).
fn module(body: &str, pages: u32) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  {IMPORTS}
  (memory (export "memory") {pages})
  (global $heap (mut i32) (i32.const 0x10000))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2000) "data/a.txt")
  (data (i32.const 2100) "data/")
  (data (i32.const 2200) "../x")
  (data (i32.const 2300) "nope.txt")
  (data (i32.const 2400) "a\5cb")
  (data (i32.const 2500) "c:x")
  (data (i32.const 2600) "/abs")
  (data (i32.const 2700) "data//a")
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

#[derive(Default)]
struct Files(BTreeMap<String, Vec<u8>>);

impl HostApi for Files {
    fn asset_read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.get(path).cloned()
    }
    fn asset_exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    fn asset_list(&self, prefix: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect()
    }
}

fn files() -> Files {
    let mut f = Files::default();
    f.0.insert("data/a.txt".into(), b"hello".to_vec());
    f.0.insert("data/b.bin".into(), vec![1, 2, 3]);
    f.0.insert("other.txt".into(), b"x".to_vec());
    f
}

fn load(body: &str, host: Files) -> GameModule {
    let mut m = GameModule::load(&module(body, 2)).unwrap();
    m.set_host(Box::new(host));
    m
}

fn run(m: &mut GameModule) -> anyhow::Result<Vec<i32>> {
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let out = m.run_system(0, 0.0, &b.finish())?;
    let rows = ymer_script::rows::parse_rows(&out.rows, 48).unwrap();
    Ok(rows[0]
        .1
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

fn slot(i: usize, call: &str) -> String {
    format!(
        "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
        i * 4
    )
}

#[test]
fn asset_read_returns_the_size_and_copies_the_bytes() {
    // Slot 0: read into 3000 (cap 64); slot 1: first byte copied; slot 2: size query (cap 0);
    // slot 3: cap too small; slot 4: missing file.
    let body = [
        slot(
            0,
            "(call $ar (i32.const 2000) (i32.const 10) (i32.const 3000) (i32.const 64))",
        ),
        slot(1, "(i32.load8_u (i32.const 3004))"),
        slot(
            2,
            "(call $ar (i32.const 2000) (i32.const 10) (i32.const 0) (i32.const 0))",
        ),
        slot(
            3,
            "(call $ar (i32.const 2000) (i32.const 10) (i32.const 3100) (i32.const 4))",
        ),
        slot(
            4,
            "(call $ar (i32.const 2300) (i32.const 8) (i32.const 3000) (i32.const 64))",
        ),
        slot(5, "(i32.load8_u (i32.const 3100))"),
    ]
    .join("\n");
    let mut m = load(&body, files());
    let s = run(&mut m).unwrap();
    assert_eq!(s[0], 5);
    assert_eq!(s[1], i32::from(b'o'));
    assert_eq!(s[2], 5);
    assert_eq!(s[3], -2);
    assert_eq!(s[4], -1);
    assert_eq!(s[5], 0, "nothing was written for -2");
}

#[test]
fn asset_exists_answers_1_or_0() {
    let body = [
        slot(0, "(call $ae (i32.const 2000) (i32.const 10))"),
        slot(1, "(call $ae (i32.const 2300) (i32.const 8))"),
    ]
    .join("\n");
    let s = run(&mut load(&body, files())).unwrap();
    assert_eq!((s[0], s[1]), (1, 0));
}

#[test]
fn asset_list_gives_sorted_nul_terminated_names() {
    // Slot 0: list "data/" into 3000; slot 1: size query; slot 2: too small; slot 3: list ""
    // (everything).
    let body = [
        slot(
            0,
            "(call $al (i32.const 2100) (i32.const 5) (i32.const 3000) (i32.const 256))",
        ),
        slot(
            1,
            "(call $al (i32.const 2100) (i32.const 5) (i32.const 0) (i32.const 0))",
        ),
        slot(
            2,
            "(call $al (i32.const 2100) (i32.const 5) (i32.const 3500) (i32.const 3))",
        ),
        slot(
            3,
            "(call $al (i32.const 2100) (i32.const 0) (i32.const 4000) (i32.const 256))",
        ),
    ]
    .join("\n");
    let mut m = load(&body, files());
    let s = run(&mut m).unwrap();
    let expected = b"data/a.txt\0data/b.bin\0";
    assert_eq!(s[0], expected.len() as i32);
    assert_eq!(s[1], expected.len() as i32);
    assert_eq!(s[2], -2);
    assert_eq!(s[3], (expected.len() + "other.txt\0".len()) as i32);
}

#[test]
fn listed_bytes_are_written_where_asked() {
    // Read back the list's bytes from guest memory through a second probe: copy 4 bytes at
    // 3000+5 ("a.tx") and the NUL at 3000+10 into slots.
    let body = [
        slot(
            0,
            "(call $al (i32.const 2100) (i32.const 5) (i32.const 3000) (i32.const 256))",
        ),
        slot(1, "(i32.load (i32.const 3005))"),
        slot(2, "(i32.load8_u (i32.const 3010))"),
        slot(3, "(i32.load8_u (i32.const 3011))"),
    ]
    .join("\n");
    let s = run(&mut load(&body, files())).unwrap();
    assert_eq!(s[1], i32::from_le_bytes(*b"a.tx"));
    assert_eq!(s[2], 0);
    assert_eq!(s[3], i32::from(b'd'), "the next name follows");
}

#[test]
fn invalid_paths_are_minus_3_for_every_import() {
    let mut body = Vec::new();
    let bad = [(2200, 4), (2400, 3), (2500, 3), (2600, 4), (2700, 7)];
    for (i, (p, l)) in bad.iter().enumerate() {
        body.push(slot(
            i,
            &format!("(call $ar (i32.const {p}) (i32.const {l}) (i32.const 3000) (i32.const 64))"),
        ));
    }
    body.push(slot(5, "(call $ae (i32.const 2200) (i32.const 4))"));
    body.push(slot(
        6,
        "(call $al (i32.const 2200) (i32.const 4) (i32.const 3000) (i32.const 64))",
    ));
    // An empty path for read/exists, and an enormous length (checked before any copy).
    body.push(slot(
        7,
        "(call $ar (i32.const 2000) (i32.const 0) (i32.const 3000) (i32.const 64))",
    ));
    body.push(slot(
        8,
        "(call $ae (i32.const 2000) (i32.const 0x10000000))",
    ));
    let s = run(&mut load(&body.join("\n"), files())).unwrap();
    assert_eq!(&s[..9], &[-3; 9]);
}

#[test]
fn path_rules() {
    for ok in ["a", "data/a.txt", "levels/1/map.json", "å/ö.txt", "x.y.z"] {
        assert!(valid_asset_path(ok, false), "{ok}");
    }
    for bad in [
        "", "/a", "a/", "a//b", "..", "a/../b", "./a", "a/./b", "a\\b", "c:x", "a\0b",
    ] {
        assert!(!valid_asset_path(bad, false), "{bad:?}");
    }
    // A list prefix may be empty or end with `/`.
    assert!(valid_asset_path("", true));
    assert!(valid_asset_path("data/", true));
    assert!(valid_asset_path("data/lv", true));
    assert!(!valid_asset_path("../", true));
    assert!(!valid_asset_path(&"a".repeat(257), false));
    assert!(valid_asset_path(&"a".repeat(256), false));
}

#[test]
fn without_a_host_there_are_no_files() {
    let body = [
        slot(
            0,
            "(call $ar (i32.const 2000) (i32.const 10) (i32.const 3000) (i32.const 64))",
        ),
        slot(1, "(call $ae (i32.const 2000) (i32.const 10))"),
        slot(
            2,
            "(call $al (i32.const 2100) (i32.const 5) (i32.const 3000) (i32.const 64))",
        ),
    ]
    .join("\n");
    let mut m = GameModule::load(&module(&body, 2)).unwrap();
    let s = run(&mut m).unwrap();
    assert_eq!((s[0], s[1], s[2]), (-1, 0, 0));
}

#[test]
fn reading_a_large_file_costs_fuel() {
    let mut f = Files::default();
    f.0.insert("data/a.txt".into(), vec![7u8; 1 << 20]);
    let body = slot(
        0,
        "(call $ar (i32.const 2000) (i32.const 10) (i32.const 0x10000) (i32.const 0x200000))",
    );
    let limits = Limits {
        fuel: 200_000,
        ..Limits::default()
    };
    let mut m = GameModule::load_with_limits(&module(&body, 64), limits).unwrap();
    m.set_host(Box::new(f));
    let err = run(&mut m).unwrap_err();
    assert!(format!("{err:#}").contains("bränslet"), "{err:#}");
}

#[test]
fn an_output_pointer_outside_memory_traps() {
    let body = slot(
        0,
        "(call $ar (i32.const 2000) (i32.const 10) (i32.const 0x7FFFFFF0) (i32.const 64))",
    );
    let err = run(&mut load(&body, files())).unwrap_err();
    assert!(format!("{err:#}").contains("asset_read"), "{err:#}");
}
