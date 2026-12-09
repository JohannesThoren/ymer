//! E-2: a module reads the game's files through `asset_read`, `asset_exists` and
//! `asset_list`, via `GameRuntime`'s asset source, so a mod that shadows a file is what the
//! module sees.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::mods::{OverlayAssets, protected_paths};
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

const DESC: &str = r#"{"components":[{"name":"Probe","fields":[{"name":"v","type":"i32x4"}],
 "default":{"v":[0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}]}"#;

/// Per row: v[0] = asset_read("data/level.txt") size, v[1] = its first byte,
/// v[2] = asset_exists("data/level.txt"), v[3] = asset_list("data/") byte count.
fn module() -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "asset_read" (func $ar (param i32 i32 i32 i32) (result i32)))
  (import "ymer" "asset_exists" (func $ae (param i32 i32) (result i32)))
  (import "ymer" "asset_list" (func $al (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 3000) "data/level.txt")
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
    (i32.store (local.get $a) (call $ar (i32.const 3000) (i32.const 14) (i32.const 4000) (i32.const 256)))
    (i32.store (i32.add (local.get $a) (i32.const 4)) (i32.load8_u (i32.const 4000)))
    (i32.store (i32.add (local.get $a) (i32.const 8)) (call $ae (i32.const 3000) (i32.const 14)))
    (i32.store (i32.add (local.get $a) (i32.const 12)) (call $al (i32.const 3000) (i32.const 5) (i32.const 0) (i32.const 0)))
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn base(level: Option<&str>) -> HashMap<String, Vec<u8>> {
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Files", module: "game.wasm", start_scene: "s.scene")"#
            .to_vec(),
    );
    files.insert(
        "s.scene".to_string(),
        br#"(entities: [(id: 1, components: {}, dynamic: {"Probe": {"v": [0, 0, 0, 0]}})])"#
            .to_vec(),
    );
    files.insert("game.wasm".to_string(), module());
    if let Some(level) = level {
        files.insert("data/level.txt".to_string(), level.as_bytes().to_vec());
    }
    files
}

fn probe(source: Arc<dyn AssetSource>) -> Vec<i32> {
    let mut rt = GameRuntime::load(source).unwrap();
    rt.step(0.016).unwrap();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q.single(rt.world()).unwrap();
    match dc.get("Probe").and_then(|p| p.get("v")) {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_module_reads_a_game_file() {
    let v = probe(Arc::new(Mem(base(Some("Level one")))));
    // "data/level.txt\0" is 15 bytes.
    assert_eq!(v, [9, i32::from(b'L'), 1, 15]);
}

#[test]
fn a_missing_file_is_minus_1_and_does_not_exist() {
    let v = probe(Arc::new(Mem(base(None))));
    assert_eq!(v, [-1, 0, 0, 0]);
}

#[test]
fn a_mod_that_shadows_a_file_is_what_the_module_reads() {
    let files = base(Some("Level one"));
    let manifest = ymer_runtime::manifest::GameManifest::from_ron(
        std::str::from_utf8(&files["game.ron"]).unwrap(),
    )
    .unwrap();
    let pack = ModPack::from_files(vec![
        (
            "mod.json".to_string(),
            br#"{"id":"hard","version":"1.0.0","api":1,"name":"hard"}"#.to_vec(),
        ),
        ("data/level.txt".to_string(), b"Hard mode!".to_vec()),
        ("data/extra.txt".to_string(), b"+".to_vec()),
    ])
    .unwrap();
    let overlay = OverlayAssets::new(
        Arc::new(Mem(files)),
        vec![pack],
        &protected_paths(&manifest),
    );
    let v = probe(Arc::new(overlay));
    // "data/extra.txt\0data/level.txt\0" is 30 bytes.
    assert_eq!(v, [10, i32::from(b'H'), 1, 30]);
}
