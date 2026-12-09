//! E-17: mods for modules. `mods_list`, `mods_digest` and `mods_set_enabled` through
//! `GameRuntime`, the digest and list helpers in `ymer_runtime::mods`, and the runner's stored
//! choice (`prepare_mods`, `FileModChoices`).

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::mods::{
    FileModChoices, ModChoices, ModInfo, ModSettings, mods_digest, mods_list_json,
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

fn pack(id: &str, version: &str, extra: &[(&str, &[u8])], module: Option<Vec<u8>>) -> ModPack {
    let module_field = if module.is_some() {
        r#","module":"mod.wasm""#
    } else {
        ""
    };
    let mut files = vec![(
        "mod.json".to_string(),
        format!(r#"{{"id":"{id}","version":"{version}","api":1,"name":"{id}"{module_field}}}"#)
            .into_bytes(),
    )];
    for (p, b) in extra {
        files.push((p.to_string(), b.to_vec()));
    }
    if let Some(wasm) = module {
        files.push(("mod.wasm".to_string(), wasm));
    }
    ModPack::from_files(files).unwrap()
}

fn sha(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

#[test]
fn the_digest_covers_active_mods_in_id_order_only() {
    let a = pack("a", "1.0", &[("x.txt", b"1")], None);
    let b = pack("b", "2.0", &[("y.txt", b"2")], None);
    let ia = ModInfo::of(&a, true);
    let ib = ModInfo::of(&b, true);
    assert_eq!(ia.digest, a.digest());
    assert_eq!(
        (ia.version.as_str(), ia.active, ia.enabled),
        ("1.0", true, true)
    );

    let (n, d) = mods_digest(&[ia.clone(), ib.clone()]);
    assert_eq!(n, 2);
    assert_eq!(
        mods_digest(&[ib.clone(), ia.clone()]),
        (2, d),
        "the order the mods were found in does not matter"
    );
    let mut expected = Vec::new();
    for info in [&ia, &ib] {
        expected.extend_from_slice(&(info.id.len() as u64).to_le_bytes());
        expected.extend_from_slice(info.id.as_bytes());
        expected.extend_from_slice(&info.digest);
    }
    assert_eq!(
        d,
        sha(&expected),
        "SHA-256 over (id length, id, pack digest)"
    );

    let off = ModInfo::of(&b, false);
    assert_eq!(
        mods_digest(&[ia.clone(), off]),
        mods_digest(std::slice::from_ref(&ia))
    );
    assert_eq!(mods_digest(&[]), (0, ymer_script::EMPTY_MODS_DIGEST));

    let changed = pack("b", "2.0", &[("y.txt", b"3")], None);
    assert_ne!(
        mods_digest(&[ia, ModInfo::of(&changed, true)]).1,
        d,
        "a changed file changes the digest"
    );
}

#[test]
fn the_list_is_json_sorted_by_id() {
    let a = pack("a", "1.0", &[], None);
    let z = pack("z-mod", "0.3", &[], None);
    let mut off = ModInfo::of(&a, true);
    off.enabled = false;
    let json = mods_list_json(&[ModInfo::of(&z, false), off]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        v,
        serde_json::json!([
            {"id": "a", "version": "1.0", "digest": hex(a.digest()), "active": true, "enabled": false},
            {"id": "z-mod", "version": "0.3", "digest": hex(z.digest()), "active": false, "enabled": false},
        ])
    );
    assert_eq!(mods_list_json(&[]), "[]");
}

#[test]
fn settings_and_the_file_choice_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saves").join("Game.mods.json");
    assert!(ModSettings::load(&path).is_enabled("a"), "no file: all on");

    let mut choices = FileModChoices::open(&path);
    choices.set_enabled("a", false).unwrap();
    choices.set_enabled("b", false).unwrap();
    choices.set_enabled("b", true).unwrap();
    let settings = ModSettings::load(&path);
    assert!(!settings.is_enabled("a"));
    assert!(settings.is_enabled("b"));

    std::fs::write(&path, b"not json").unwrap();
    assert!(
        ModSettings::load(&path).is_enabled("a"),
        "a broken file is logged and ignored"
    );
}

#[test]
fn the_runner_skips_disabled_mods_but_lists_them() {
    use ymer_runtime::runner::{mod_settings_path, prepare_mods};
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path();
    for (id, file) in [("a", "a.txt"), ("b", "b.txt")] {
        let p = pack(id, "1", &[(file, id.as_bytes())], None);
        let folder = exe.join("mods").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes) in &p.files {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
    }
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "My Game", module: "game.wasm", start_scene: "s.scene")"#
            .to_vec(),
    );
    let base: Arc<dyn AssetSource> = Arc::new(MemSource(files));
    let path = mod_settings_path(exe, "My Game");
    assert_eq!(path, exe.join("saves").join("My_Game.mods.json"));

    let setup = prepare_mods(base.clone(), exe, false).unwrap();
    assert_eq!(setup.packs.len(), 2);
    assert!(setup.catalog.iter().all(|m| m.active && m.enabled));
    let mut choices = setup.choices.expect("the runner stores the choice");
    choices.set_enabled("b", false).unwrap();

    let setup = prepare_mods(base.clone(), exe, false).unwrap();
    let ids: Vec<&str> = setup.packs.iter().map(|p| p.manifest.id.as_str()).collect();
    assert_eq!(ids, ["a"], "b is not loaded");
    assert!(setup.source.exists("a.txt"));
    assert!(!setup.source.exists("b.txt"), "b's files are not layered");
    let b = setup.catalog.iter().find(|m| m.id == "b").unwrap();
    assert_eq!((b.active, b.enabled), (false, false), "but b is listed");

    let setup = prepare_mods(base, exe, true).unwrap();
    assert!(setup.packs.is_empty() && setup.catalog.is_empty() && setup.choices.is_none());
}

// ------------------------------------------------------------ the imports through GameRuntime

const DESC: &str = r#"{"components":[{"name":"Probe","fields":[
 {"name":"a","type":"i32"},{"name":"b","type":"i32"},{"name":"c","type":"i32"},
 {"name":"d","type":"i32"},{"name":"e","type":"u32"}],"default":{}}],
 "systems":[{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// a = mods_list length, b = mods_digest count, c = set_enabled("b", off),
/// d = set_enabled("zz", on), e = the digest's first four bytes (little-endian).
fn module() -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (import "ymer" "mods_list" (func $list (param i32 i32) (result i32)))
  (import "ymer" "mods_digest" (func $digest (param i32) (result i32)))
  (import "ymer" "mods_set_enabled" (func $set (param i32 i32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 3000) "b")
  (data (i32.const 3010) "zz")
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
    (if (i32.gt_u (i32.load (local.get $ptr)) (i32.const 0)) (then
      (i32.store (local.get $a) (call $list (i32.const 3100) (i32.const 1024)))
      (i32.store (i32.add (local.get $a) (i32.const 4)) (call $digest (i32.const 2400)))
      (i32.store (i32.add (local.get $a) (i32.const 8)) (call $set (i32.const 3000) (i32.const 1) (i32.const 0)))
      (i32.store (i32.add (local.get $a) (i32.const 12)) (call $set (i32.const 3010) (i32.const 2) (i32.const 1)))
      (i32.store (i32.add (local.get $a) (i32.const 16)) (i32.load (i32.const 2400)))))
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn probe(rt: &mut GameRuntime, component: &str) -> [i64; 5] {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q
        .iter(rt.world())
        .find(|dc| dc.get(component).is_some())
        .expect("the probe entity");
    let fields = dc.get(component).unwrap();
    let get = |n: &str| match fields.get(n) {
        Some(DynamicValue::I32(v)) => i64::from(*v),
        Some(DynamicValue::U32(v)) => i64::from(*v),
        other => panic!("{n}: {other:?}"),
    };
    [get("a"), get("b"), get("c"), get("d"), get("e")]
}

#[test]
fn the_imports_answer_from_the_runtimes_mod_list() {
    let wasm = module();
    let m = pack("m", "1.0", &[], Some(wasm.clone()));
    let b = pack("b", "2.0", &[("data.txt", b"x")], None);
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "G", module: "game.wasm", start_scene: "main.scene")"#
            .to_vec(),
    );
    files.insert(
        "main.scene".to_string(),
        br#"(entities: [
  (id: 0, components: {}, dynamic: {"Probe": {}}),
  (id: 1, components: {}, dynamic: {"m/Probe": {}}),
])"#
        .to_vec(),
    );
    files.insert("game.wasm".to_string(), wasm);
    let mut rt =
        GameRuntime::load_with_mods(Arc::new(MemSource(files)), &[m.clone(), b.clone()]).unwrap();

    // By default the list is the mods the runtime was loaded with, all active.
    let catalog = rt.mod_catalog();
    assert_eq!(
        catalog.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["b", "m"]
    );
    let json = mods_list_json(&catalog);
    let (count, digest) = mods_digest(&catalog);
    assert_eq!(count, 2);

    rt.step(0.1).unwrap();
    let first4 = i64::from(u32::from_le_bytes(digest[..4].try_into().unwrap()));
    let game = probe(&mut rt, "Probe");
    assert_eq!(game, [json.len() as i64, 2, 0, -1, first4]);
    // The mod runs after the game, so it already sees b's new `"enabled": false`.
    let after = mods_list_json(&rt.mod_catalog());
    assert_eq!(after.len(), json.len() + 1);
    let modp = probe(&mut rt, "m/Probe");
    assert_eq!(
        modp,
        [after.len() as i64, 2, -6, -6, first4],
        "a mod module may read the list but not choose"
    );

    // The choice applies at the next load: b is still active, but no longer enabled.
    let b_now = rt.mod_catalog().into_iter().find(|i| i.id == "b").unwrap();
    assert_eq!((b_now.active, b_now.enabled), (true, false));
    assert_eq!(
        mods_digest(&rt.mod_catalog()),
        (2, digest),
        "the digest is unchanged"
    );

    // A host-provided list (the runner's) with an inactive mod and a choice store.
    #[derive(Clone, Default)]
    struct Record(Arc<std::sync::Mutex<Vec<String>>>);
    impl ModChoices for Record {
        fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
            self.0.lock().unwrap().push(format!("{id} {on}"));
            Ok(())
        }
    }
    let record = Record::default();
    rt.set_mod_choices(Box::new(record.clone()));
    rt.set_mod_catalog(vec![ModInfo::of(&m, true), ModInfo::of(&b, false)]);
    rt.step(0.1).unwrap();
    let game = probe(&mut rt, "Probe");
    assert_eq!(game[1], 1, "only m is active");
    assert_eq!(*record.0.lock().unwrap(), ["b false"]);
}
