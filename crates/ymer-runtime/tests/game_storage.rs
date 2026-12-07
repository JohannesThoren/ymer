//! Storage host imports (`storage_read`, `storage_write`, `storage_remove`) through
//! `GameRuntime`, and the `Storage` implementations behind them. The module is
//! hand-written WAT that stores the return codes in the fields of one `Probe` entity.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::storage::{
    FileStorage, MAX_TOTAL_BYTES, MAX_VALUE_BYTES, MemoryStorage, Storage, StorageError,
};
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

const MISSING: u32 = -1i32 as u32;
const TOO_SMALL: u32 = -2i32 as u32;
const INVALID_KEY: u32 = -3i32 as u32;
const TOO_LARGE: u32 = -4i32 as u32;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// The key is at address 2000, the value `hello` at 3000, scratch space at 5000.
/// `body` runs once per row with `$a` = address of the row's payload (fields a, b, c, d).
fn module(key: &str, body: &str) -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "storage_read" (func $sr (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "storage_write" (func $sw (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "storage_remove" (func $rm (param i32 i32) (result i32)))
  (memory (export "memory") 40)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2000) "{key_esc}")
  (data (i32.const 3000) "hello")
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
        key_esc = esc(key.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn store(field: u32, expr: &str) -> String {
    format!(
        "(i32.store (i32.add (local.get $a) (i32.const {})) {expr})",
        field * 4
    )
}

fn read_call(key: &str, ptr: u32, cap: u32) -> String {
    format!(
        "(call $sr (i32.const 2000) (i32.const {}) (i32.const {ptr}) (i32.const {cap}))",
        key.len()
    )
}

fn write_call(key: &str, len: u32) -> String {
    format!(
        "(call $sw (i32.const 2000) (i32.const {}) (i32.const 3000) (i32.const {len}))",
        key.len()
    )
}

fn remove_call(key: &str) -> String {
    format!("(call $rm (i32.const 2000) (i32.const {}))", key.len())
}

fn runtime(wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), SCENE.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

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

#[test]
fn module_round_trips_a_value_through_the_default_memory_storage() {
    let key = "slot1";
    let body = [
        store(0, &write_call(key, 5)),
        store(1, &read_call(key, 5000, 16)),
        store(2, "(i32.load8_u (i32.const 5000))"),
        store(3, &read_call(key, 5000, 2)),
    ]
    .join("\n");
    let mut rt = runtime(module(key, &body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt), [0, 5, u32::from(b'h'), TOO_SMALL]);
}

#[test]
fn size_probe_missing_and_remove() {
    let key = "slot2";
    // a: read of a missing key, b: size probe after a write, c: remove, d: read after remove.
    let body = [
        store(0, &read_call(key, 0, 0)),
        format!("(drop {})", write_call(key, 5)),
        store(1, &read_call(key, 0, 0)),
        store(2, &remove_call(key)),
        store(3, &read_call(key, 5000, 16)),
    ]
    .join("\n");
    let mut rt = runtime(module(key, &body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt), [MISSING, 5, 1, MISSING]);
}

#[test]
fn escaping_keys_are_rejected_and_nothing_is_written_outside() {
    let dir = tempfile::tempdir().unwrap();
    let saves = dir.path().join("saves");
    for key in ["../evil", "a/b", "..", ".hidden"] {
        let body = [
            store(0, &write_call(key, 5)),
            store(1, &read_call(key, 5000, 16)),
            store(2, &remove_call(key)),
        ]
        .join("\n");
        let mut rt = runtime(module(key, &body));
        rt.set_storage(Box::new(FileStorage::for_game(&saves, "Host").unwrap()));
        rt.step(0.016).unwrap();
        assert_eq!(probe(&mut rt)[..3], [INVALID_KEY; 3], "key {key:?}");
    }
    assert!(!dir.path().join("evil").exists());
    assert!(!saves.join("evil").exists());
    assert!(!saves.join("Host").join("evil").exists());
    // Nothing valid was written, so the game's directory was never even created.
    assert!(!saves.join("Host").exists(), "nothing should be stored");
}

#[test]
fn value_over_the_limit_is_refused_with_code_minus_4() {
    let key = "big";
    let body = store(0, &write_call(key, MAX_VALUE_BYTES as u32 + 1));
    let mut rt = runtime(module(key, &body));
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[0], TOO_LARGE);
}

#[test]
fn file_storage_limits_per_value_and_in_total() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = FileStorage::for_game(dir.path(), "Limits").unwrap();
    let mib = vec![7u8; MAX_VALUE_BYTES];
    assert_eq!(
        s.write("over", &vec![0u8; MAX_VALUE_BYTES + 1]),
        Err(StorageError::ValueTooLarge)
    );
    let slots = MAX_TOTAL_BYTES / MAX_VALUE_BYTES;
    for i in 0..slots {
        s.write(&format!("k{i}"), &mib).unwrap();
    }
    assert_eq!(s.write("one-more", b"x"), Err(StorageError::QuotaExceeded));
    // Replacing a value with one of the same size does not count twice.
    s.write("k0", &mib).unwrap();
    // Removing frees the space again.
    assert_eq!(s.remove("k1"), Ok(true));
    s.write("one-more", b"x").unwrap();
    assert_eq!(s.read("one-more").unwrap().as_deref(), Some(&b"x"[..]));
}

#[test]
fn file_storage_basics_and_atomic_write_leaves_no_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = FileStorage::for_game(dir.path(), "Basics").unwrap();
    assert_eq!(s.read("a"), Ok(None));
    assert_eq!(s.remove("a"), Ok(false));
    s.write("a", b"one").unwrap();
    s.write("a", b"three").unwrap();
    assert_eq!(s.read("a").unwrap().as_deref(), Some(&b"three"[..]));
    s.write("empty", b"").unwrap();
    assert_eq!(s.read("empty").unwrap().as_deref(), Some(&b""[..]));
    let mut names: Vec<String> = std::fs::read_dir(dir.path().join("Basics"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["a", "empty"]);
    for bad in [
        "",
        "..",
        ".",
        "a/b",
        "a\\b",
        "../x",
        ".tmp",
        "a\0b",
        &"k".repeat(200),
    ] {
        assert_eq!(s.read(bad), Err(StorageError::InvalidKey), "{bad:?}");
        assert_eq!(s.write(bad, b"x"), Err(StorageError::InvalidKey), "{bad:?}");
        assert_eq!(s.remove(bad), Err(StorageError::InvalidKey), "{bad:?}");
    }
}

#[test]
fn game_name_cannot_escape_the_saves_directory() {
    let dir = tempfile::tempdir().unwrap();
    let saves = dir.path().join("saves");
    let mut s = FileStorage::for_game(&saves, "../../x").unwrap();
    assert!(s.root().starts_with(&saves), "{:?}", s.root());
    s.write("k", b"v").unwrap();
    assert!(s.root().join("k").is_file());
    assert!(!dir.path().join("x").exists());
}

#[test]
fn memory_storage_has_the_same_rules() {
    let mut s = MemoryStorage::new();
    s.write("a", b"1").unwrap();
    assert_eq!(s.read("a").unwrap().as_deref(), Some(&b"1"[..]));
    assert_eq!(s.write("../a", b"1"), Err(StorageError::InvalidKey));
    assert_eq!(
        s.write("big", &vec![0; MAX_VALUE_BYTES + 1]),
        Err(StorageError::ValueTooLarge)
    );
    assert_eq!(s.remove("a"), Ok(true));
    assert_eq!(s.remove("a"), Ok(false));
}

#[test]
fn saved_value_persists_across_two_runtimes_with_file_storage() {
    let dir = tempfile::tempdir().unwrap();
    let key = "progress";
    // a: what the read found (size or -1); the first run then writes `hello`.
    let body = [
        store(0, &read_call(key, 5000, 16)),
        store(1, "(i32.load8_u (i32.const 5000))"),
        format!(
            "(if (i32.lt_s (i32.load (i32.add (local.get $a) (i32.const 0))) (i32.const 0))
               (then (drop {})))",
            write_call(key, 5)
        ),
    ]
    .join("\n");
    let wasm = module(key, &body);

    let mut first = runtime(wasm.clone());
    first.set_storage(Box::new(FileStorage::for_game(dir.path(), "Host").unwrap()));
    first.step(0.016).unwrap();
    assert_eq!(probe(&mut first)[0], MISSING);
    drop(first);

    let mut second = runtime(wasm);
    second.set_storage(Box::new(FileStorage::for_game(dir.path(), "Host").unwrap()));
    second.step(0.016).unwrap();
    let p = probe(&mut second);
    assert_eq!((p[0], p[1]), (5, u32::from(b'h')));
}
