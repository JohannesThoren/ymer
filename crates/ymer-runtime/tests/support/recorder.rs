//! A generic hand-written test module (WAT) for the runtime tests of E-6 to E-9.
//!
//! Every `ymer_run_system(id, ...)` call stores its input blob in the game's storage
//! under `sys<id>` (ids 0 to 7), copies the input to the output, applies the system's
//! patches (`(byte offset into the rows part, u32 value)`) and appends its command bytes
//! (`u32 command_count` and the commands, as in `docs/abi.md`). The optional export
//! `ymer_spawned(token, entity)` appends the pair to a list stored under `spawned`.
//! [`Recorded`] is the storage the test reads back.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use ymer_core::AssetSource;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::storage::{Storage, StorageError};

#[derive(Default)]
pub struct MemSource(pub HashMap<String, Vec<u8>>);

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

pub const GAME_RON: &str = r#"GameManifest(
    format: 1,
    name: "Toy",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

/// Storage shared between the runtime and the test.
#[derive(Clone, Default)]
pub struct Recorded(pub Arc<Mutex<BTreeMap<String, Vec<u8>>>>);

impl Storage for Recorded {
    fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.0.lock().unwrap().insert(key.into(), value.to_vec());
        Ok(())
    }
    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        Ok(self.0.lock().unwrap().remove(key).is_some())
    }
}

impl Recorded {
    /// The last input blob of system `id`.
    pub fn input(&self, id: u32) -> Vec<u8> {
        self.0
            .lock()
            .unwrap()
            .get(&format!("sys{id}"))
            .cloned()
            .unwrap_or_else(|| panic!("system {id} never ran"))
    }

    /// `(token, entity)` pairs reported through `ymer_spawned`, in call order.
    pub fn spawned(&self) -> Vec<(u32, u32)> {
        let Some(b) = self.0.lock().unwrap().get("spawned").cloned() else {
            return Vec::new();
        };
        let n = u32s(&b)[0] as usize;
        u32s(&b[4..4 + n * 8])
            .chunks(2)
            .map(|p| (p[0], p[1]))
            .collect()
    }
}

/// What one system does: patches to its output rows and the command part.
#[derive(Clone, Default)]
pub struct Script {
    pub patches: Vec<(u32, u32)>,
    /// `u32 command_count` followed by the commands; empty means "no commands".
    pub commands: Vec<u8>,
}

impl Script {
    pub fn patch(mut self, offset: u32, value: u32) -> Self {
        self.patches.push((offset, value));
        self
    }
    pub fn patch_f32(self, offset: u32, value: f32) -> Self {
        self.patch(offset, value.to_bits())
    }
    pub fn commands(mut self, words: &[u32]) -> Self {
        self.commands = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self
    }
    fn bytes(&self) -> Vec<u8> {
        let mut b = (self.patches.len() as u32).to_le_bytes().to_vec();
        for (o, v) in &self.patches {
            b.extend(o.to_le_bytes());
            b.extend(v.to_le_bytes());
        }
        if self.commands.is_empty() {
            b.extend(0u32.to_le_bytes());
        } else {
            b.extend(&self.commands);
        }
        b
    }
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

pub fn u32s(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

pub fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// The module: `desc` is the `Description` JSON; `scripts[id]` is system `id`'s script.
pub fn module(desc: &str, scripts: &[(u32, Script)]) -> Vec<u8> {
    let json = desc.replace('\n', " ");
    let mut table = Vec::new();
    let mut blobs = Vec::new();
    let base = 8256u32;
    for id in 0..8u32 {
        let script = scripts
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        let b = script.bytes();
        table.extend((base + blobs.len() as u32).to_le_bytes());
        table.extend((b.len() as u32).to_le_bytes());
        blobs.extend(b);
    }
    assert!(blobs.len() < 4000, "scripts too large");
    format!(
        r#"(module
  (import "ymer" "storage_write" (func $sw (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 32)
  (global $heap (mut i32) (i32.const 65536))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 7000) "sys0sys1sys2sys3sys4sys5sys6sys7spawned")
  (data (i32.const 8192) "{table}")
  (data (i32.const 8256) "{blobs}")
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
    (local $out i32) (local $s i32) (local $slen i32) (local $np i32) (local $i i32)
    (local $cmdp i32) (local $cmdlen i32) (local $p i32)
    (drop (call $sw (i32.add (i32.const 7000) (i32.mul (local.get $id) (i32.const 4))) (i32.const 4)
                    (local.get $ptr) (local.get $len)))
    (local.set $s (i32.load (i32.add (i32.const 8192) (i32.mul (local.get $id) (i32.const 8)))))
    (local.set $slen (i32.load (i32.add (i32.const 8196) (i32.mul (local.get $id) (i32.const 8)))))
    (local.set $np (i32.load (local.get $s)))
    (local.set $cmdp (i32.add (local.get $s) (i32.add (i32.const 4) (i32.mul (local.get $np) (i32.const 8)))))
    (local.set $cmdlen (i32.sub (i32.add (local.get $s) (local.get $slen)) (local.get $cmdp)))
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (local.get $cmdlen))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $np)))
        (local.set $p (i32.add (local.get $s) (i32.add (i32.const 4) (i32.mul (local.get $i) (i32.const 8)))))
        (i32.store (i32.add (local.get $out) (i32.load (local.get $p))) (i32.load offset=4 (local.get $p)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (memory.copy (i32.add (local.get $out) (local.get $len)) (local.get $cmdp) (local.get $cmdlen))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (local.get $cmdlen)))))
  (func (export "ymer_spawned") (param $token i32) (param $entity i32)
    (local $n i32) (local $p i32)
    (local.set $n (i32.load (i32.const 12288)))
    (local.set $p (i32.add (i32.const 12292) (i32.mul (local.get $n) (i32.const 8))))
    (i32.store (local.get $p) (local.get $token))
    (i32.store offset=4 (local.get $p) (local.get $entity))
    (local.set $n (i32.add (local.get $n) (i32.const 1)))
    (i32.store (i32.const 12288) (local.get $n))
    (drop (call $sw (i32.const 7032) (i32.const 7) (i32.const 12288)
                    (i32.add (i32.const 4) (i32.mul (local.get $n) (i32.const 8)))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        table = esc(&table),
        blobs = esc(&blobs),
    )
    .into_bytes()
}

/// A runtime over `scene` (RON) and the module, with [`Recorded`] storage.
pub fn runtime(desc: &str, scripts: &[(u32, Script)], scene: &str) -> (GameRuntime, Recorded) {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), module(desc, scripts));
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).expect("runtime loads");
    let rec = Recorded::default();
    rt.set_storage(Box::new(rec.clone()));
    (rt, rec)
}
