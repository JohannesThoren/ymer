//! E-10: scene control from the module (`scene_load`, `scene_save`, `scene_spawn`,
//! `scene_current`). Hand-written WAT whose only system runs on the single `Probe` entity and
//! uses its field `d` as a frame counter: `frame(0, ..)` runs in the first frame, and so on.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, ConsoleLog};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::storage::{MemoryStorage, Storage};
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
    name: "SceneCtl",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

fn probe_entity(id: u32, d: u32) -> String {
    format!(
        r#"(id: {id}, components: {{}}, dynamic: {{"Probe": {{"a": 0, "b": 0, "c": 0, "d": {d}}}}})"#
    )
}

fn tag(id: u32, parent: Option<u32>, v: u32) -> String {
    let parent = parent.map_or(String::new(), |p| format!("parent: Some({p}), "));
    format!(r#"(id: {id}, {parent}components: {{}}, dynamic: {{"Tag": {{"v": {v}}}}})"#)
}

fn files() -> HashMap<String, Vec<u8>> {
    let scenes = [
        (
            "scenes/main.scene",
            format!("(entities: [{}, {}])", probe_entity(0, 0), tag(1, None, 1)),
        ),
        (
            "scenes/level2.scene",
            format!(
                "(entities: [{}, {}, {}])",
                probe_entity(0, 100),
                tag(1, None, 2),
                tag(2, None, 3)
            ),
        ),
        (
            "prefabs/orc.scene",
            format!(
                "(entities: [{}, {}])",
                tag(5, None, 10),
                tag(6, Some(5), 11)
            ),
        ),
        ("prefabs/empty.scene", "(entities: [])".to_string()),
        ("bad.scene", "this is not a scene".to_string()),
        (
            "unknown.scene",
            r#"(entities: [(id: 0, components: {}, dynamic: {"Nope": {"x": 1}})])"#.to_string(),
        ),
    ];
    let mut files: HashMap<String, Vec<u8>> = scenes
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.into_bytes()))
        .collect();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files
}

const DESC: &str = r#"{"components":[
 {"name":"Probe","fields":[{"name":"a","type":"u32"},{"name":"b","type":"u32"},{"name":"c","type":"u32"},{"name":"d","type":"u32"}]},
 {"name":"Tag","fields":[{"name":"v","type":"u32"}]}],
 "systems":[{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// Strings the bodies use, at fixed addresses (address, text).
const STRINGS: &[(u32, &str)] = &[
    (3000, "scenes/level2.scene"),
    (3100, "nope.scene"),
    (3200, "../x"),
    (3300, "bad.scene"),
    (3400, "unknown.scene"),
    (3500, "storage:slot1"),
    (3600, "slot1"),
    (3700, "storage:bad key"),
    (3800, "prefabs/orc.scene"),
    (3900, "prefabs/empty.scene"),
];

/// `(ptr len)` of a string in `STRINGS`.
fn s(text: &str) -> String {
    let (at, t) = STRINGS
        .iter()
        .find(|(_, t)| *t == text)
        .expect("known string");
    format!("(i32.const {at}) (i32.const {})", t.len())
}

/// The system body: `frames[i]` runs when `Probe.d == i`, then `d` is incremented. `$a` is the
/// address of the row's Probe (fields a, b, c, d).
fn module(frames: &[&str]) -> Vec<u8> {
    let json = DESC.replace('\n', "");
    let data: String = STRINGS
        .iter()
        .map(|(at, t)| format!("(data (i32.const {at}) \"{}\")", esc(t.as_bytes())))
        .collect();
    let branches: String = frames
        .iter()
        .enumerate()
        .map(|(i, body)| {
            format!(
                "(if (i32.eq (i32.load (i32.add (local.get $a) (i32.const 12))) (i32.const {i})) (then {body}))"
            )
        })
        .collect();
    format!(
        r#"(module
  (import "ymer" "scene_load" (func $load (param i32 i32) (result i32)))
  (import "ymer" "scene_save" (func $save (param i32 i32) (result i32)))
  (import "ymer" "scene_spawn" (func $spawn (param i32 i32 i32) (result i32)))
  (import "ymer" "scene_current" (func $current (param i32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 8192))
  (data (i32.const 1024) "{json_esc}")
  {data}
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
    {branches}
    (i32.store (i32.add (local.get $a) (i32.const 12))
      (i32.add (i32.load (i32.add (local.get $a) (i32.const 12))) (i32.const 1)))
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn runtime(frames: &[&str]) -> GameRuntime {
    let mut files = files();
    files.insert("game.wasm".to_string(), module(frames));
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

/// `(field, call)`: stores the call's result in Probe field 0 to 2 (a, b, c).
fn store(field: u32, call: &str) -> String {
    format!(
        "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
        field * 4
    )
}

fn get_u32(dc: &DynamicComponent, comp: &str, field: &str) -> Option<u32> {
    match dc.get(comp)?.get(field)? {
        DynamicValue::U32(v) => Some(*v),
        _ => None,
    }
}

/// Probe fields a, b, c, d.
fn probe(rt: &mut GameRuntime) -> [u32; 4] {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q
        .iter(rt.world())
        .find(|dc| dc.get("Probe").is_some())
        .expect("a Probe");
    ["a", "b", "c", "d"].map(|f| get_u32(dc, "Probe", f).unwrap())
}

/// Every Tag value, sorted.
fn tags(rt: &mut GameRuntime) -> Vec<u32> {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let mut v: Vec<u32> = q
        .iter(rt.world())
        .filter_map(|dc| get_u32(dc, "Tag", "v"))
        .collect();
    v.sort_unstable();
    v
}

fn errors(rt: &GameRuntime) -> String {
    rt.world()
        .resource::<ConsoleLog>()
        .entries()
        .map(|e| e.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn scene_load_switches_the_scene_at_the_end_of_the_frame() {
    let first = [
        store(0, &format!("(call $load {})", s("scenes/level2.scene"))),
        store(1, &format!("(call $load {})", s("nope.scene"))),
        store(2, &format!("(call $load {})", s("../x"))),
    ]
    .join("\n");
    let mut rt = runtime(&[&first]);
    assert_eq!(rt.current_scene(), "scenes/main.scene");
    rt.step(0.016).unwrap();
    // The old Probe is gone with the old scene; level2's Probe (d = 100) is untouched.
    assert_eq!(probe(&mut rt), [0, 0, 0, 100]);
    assert_eq!(tags(&mut rt), [2, 3]);
    assert_eq!(rt.current_scene(), "scenes/level2.scene");
}

#[test]
fn scene_load_return_codes() {
    let first = [
        store(0, &format!("(call $load {})", s("nope.scene"))),
        store(1, &format!("(call $load {})", s("../x"))),
        store(2, &format!("(call $load {})", s("bad.scene"))),
    ]
    .join("\n");
    let mut rt = runtime(&[&first]);
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(p[0] as i32, -1, "missing file");
    assert_eq!(p[1] as i32, -3, "invalid path");
    assert_eq!(p[2] as i32, -5, "not a scene");
    assert_eq!(tags(&mut rt), [1], "nothing was loaded");
}

#[test]
fn a_scene_that_fails_to_spawn_leaves_the_world_and_logs_an_error() {
    let first = store(0, &format!("(call $load {})", s("unknown.scene")));
    let mut rt = runtime(&[&first]);
    rt.step(0.016)
        .expect("a failed load does not stop the game");
    assert_eq!(probe(&mut rt), [0, 0, 0, 1], "queued: 0, world kept");
    assert_eq!(tags(&mut rt), [1]);
    assert_eq!(rt.current_scene(), "scenes/main.scene");
    let log = errors(&rt);
    assert!(
        log.contains("unknown.scene") && log.contains("Nope"),
        "{log}"
    );
}

#[test]
fn scene_save_to_storage_and_load_it_back() {
    let save = [
        store(0, &format!("(call $save {})", s("storage:slot1"))),
        store(1, &format!("(call $save {})", s("slot1"))),
        store(2, &format!("(call $save {})", s("storage:bad key"))),
    ]
    .join("\n");
    let load = store(0, &format!("(call $load {})", s("storage:slot1")));
    let mut rt = runtime(&[&save, &load]);
    rt.set_storage(Box::new(MemoryStorage::new()));
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert_eq!(p[..3], [0, -3i32 as u32, -3i32 as u32]);

    // The saved scene is the world at the end of frame 1 (after the system's writes).
    let saved = rt.save_scene().to_ron().unwrap();
    assert!(saved.contains("Tag"), "{saved}");

    // Change the world, then frame 2 loads the save back.
    let extra: Vec<Entity> = {
        let mut q = rt.world_mut().query::<(Entity, &DynamicComponent)>();
        q.iter(rt.world())
            .filter(|(_, dc)| dc.get("Tag").is_some())
            .map(|(e, _)| e)
            .collect()
    };
    for e in extra {
        rt.world_mut().despawn(e);
    }
    assert!(tags(&mut rt).is_empty());
    rt.step(0.016).unwrap();
    assert_eq!(tags(&mut rt), [1], "restored from storage");
    assert_eq!(probe(&mut rt)[3], 1, "Probe as saved at the end of frame 1");
    assert_eq!(rt.current_scene(), "storage:slot1");
}

#[test]
fn scene_save_writes_ron_into_the_game_storage() {
    struct Shared(Arc<std::sync::Mutex<MemoryStorage>>);
    impl Storage for Shared {
        fn read(&self, key: &str) -> Result<Option<Vec<u8>>, ymer_runtime::storage::StorageError> {
            self.0.lock().unwrap().read(key)
        }
        fn write(
            &mut self,
            key: &str,
            value: &[u8],
        ) -> Result<(), ymer_runtime::storage::StorageError> {
            self.0.lock().unwrap().write(key, value)
        }
        fn remove(&mut self, key: &str) -> Result<bool, ymer_runtime::storage::StorageError> {
            self.0.lock().unwrap().remove(key)
        }
    }
    let mem = Arc::new(std::sync::Mutex::new(MemoryStorage::new()));
    let save = store(0, &format!("(call $save {})", s("storage:slot1")));
    let mut rt = runtime(&[&save]);
    rt.set_storage(Box::new(Shared(Arc::clone(&mem))));
    rt.step(0.016).unwrap();
    let bytes = mem.lock().unwrap().read("slot1").unwrap().expect("saved");
    let scene = ymer_scene::Scene::from_ron(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert_eq!(scene.entities.len(), 2);
}

#[test]
fn scene_spawn_instantiates_a_prefab_under_a_parent() {
    let first = [
        store(
            0,
            &format!("(call $spawn {} (i32.const 0))", s("prefabs/orc.scene")),
        ),
        // Under the root the first call reserved: applied in call order, so it exists by then.
        store(
            1,
            &format!(
                "(call $spawn {} (i32.load (local.get $a)))",
                s("prefabs/orc.scene")
            ),
        ),
        store(
            2,
            &format!("(call $spawn {} (i32.const 0))", s("nope.scene")),
        ),
    ]
    .join("\n");
    let errs = [
        store(
            0,
            &format!(
                "(call $spawn {} (i32.const 999999))",
                s("prefabs/orc.scene")
            ),
        ),
        store(
            1,
            &format!("(call $spawn {} (i32.const 0))", s("prefabs/empty.scene")),
        ),
        store(
            2,
            &format!("(call $spawn {} (i32.const 0))", s("bad.scene")),
        ),
    ]
    .join("\n");
    let mut rt = runtime(&[&first, &errs]);
    rt.step(0.016).unwrap();
    let p = probe(&mut rt);
    assert!(p[0] != 0 && p[1] != 0 && p[0] != p[1], "{p:?}");
    assert_eq!(p[2], 0, "missing file");
    assert_eq!(tags(&mut rt), [1, 10, 10, 11, 11]);

    // Structure: one orc root (Tag 10) without a parent, the second orc's root under it, and
    // each Tag 11 under a Tag 10.
    let world = rt.world_mut();
    let mut q = world.query::<(Entity, &DynamicComponent, Option<&ChildOf>)>();
    let rows: Vec<(Entity, u32, Option<Entity>)> = q
        .iter(world)
        .filter_map(|(e, dc, p)| Some((e, get_u32(dc, "Tag", "v")?, p.map(|c| c.0))))
        .collect();
    let tag_of = |e: Entity| rows.iter().find(|r| r.0 == e).map(|r| r.1);
    let roots: Vec<_> = rows.iter().filter(|r| r.1 == 10 && r.2.is_none()).collect();
    assert_eq!(roots.len(), 1);
    let nested: Vec<_> = rows.iter().filter(|r| r.1 == 10 && r.2.is_some()).collect();
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].2, Some(roots[0].0));
    for child in rows.iter().filter(|r| r.1 == 11) {
        assert_eq!(child.2.and_then(tag_of), Some(10));
    }

    rt.step(0.016).unwrap();
    assert_eq!(
        probe(&mut rt)[..3],
        [0, 0, 0],
        "unknown parent, empty scene, bad scene"
    );
    assert_eq!(tags(&mut rt), [1, 10, 10, 11, 11], "nothing more spawned");
}

#[test]
fn scene_current_names_the_loaded_scene() {
    // a = length (into 5000), b = first byte, c = size query; frame 2 loads level2 (its Probe
    // has d = 100, so the module stops there).
    let first = [
        store(0, "(call $current (i32.const 5000) (i32.const 64))"),
        store(1, "(i32.load8_u (i32.const 5000))"),
        store(2, "(call $current (i32.const 0) (i32.const 0))"),
    ]
    .join("\n");
    let mut rt = runtime(&[&first]);
    rt.step(0.016).unwrap();
    assert_eq!(probe(&mut rt)[..3], [17, u32::from(b's'), 17]);
}
