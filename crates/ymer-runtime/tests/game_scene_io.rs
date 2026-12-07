//! `GameRuntime::save_scene` and `load_scene`: the world (engine and dynamic components,
//! parent links) goes out as a `Scene` and comes back, also into another runtime.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, Sprite, Time, Transform};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{DynamicComponent, DynamicValue, Scene};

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
    name: "SceneIo",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const T: &str =
    "(translation: (1.0, 2.0, 3.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";

fn scene_text() -> String {
    format!(
        r#"(entities: [
  (id: 0, components: {{}}, dynamic: {{"Counter": {{"v": 1.0}}}}),
  (id: 1, components: {{"Transform": {T}}}, dynamic: {{"Counter": {{"v": 2.0}}}}),
  (id: 2, components: {{}}, dynamic: {{"Other": {{"n": 5}}}}),
  (id: 3, parent: Some(1), components: {{"Transform": {T}, "Sprite": (texture: "a.png", size: (4.0, 5.0), color: (r: 0.5, g: 0.25, b: 1.0, a: 1.0), columns: 4, rows: 2, index: 3, flip_x: true, flip_y: false)}}, dynamic: {{}}),
])"#
    )
}

const DESC: &str = r#"{"components":[
 {"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}},
 {"name":"Other","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],
 "systems":[{"id":0,"name":"inc","reads":["Counter"],"writes":["Counter"]}]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// Adds `dt` to every `Counter.v`. Rows are 8 bytes (id, f32) after a `u32` count.
fn inc_module() -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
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
    (local $i i32) (local $n i32) (local $a i32)
    (local.set $n (i32.load (local.get $ptr)))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $ptr) (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn runtime() -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), scene_text().into_bytes());
    files.insert("game.wasm".to_string(), inc_module());
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

fn counters(rt: &mut GameRuntime) -> Vec<f32> {
    let mut out = Vec::new();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    for dc in q.iter(rt.world()) {
        if let Some(DynamicValue::F32(v)) = dc.get("Counter").and_then(|f| f.get("v")) {
            out.push(*v);
        }
    }
    out.sort_by(f32::total_cmp);
    out
}

fn entity_count(rt: &mut GameRuntime) -> usize {
    let mut q = rt.world_mut().query::<Entity>();
    q.iter(rt.world()).count()
}

fn others(rt: &mut GameRuntime) -> Vec<u32> {
    let mut out = Vec::new();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    for dc in q.iter(rt.world()) {
        if let Some(DynamicValue::U32(n)) = dc.get("Other").and_then(|f| f.get("n")) {
            out.push(*n);
        }
    }
    out
}

#[test]
fn save_then_load_restores_dynamic_components_in_the_same_runtime() {
    let mut rt = runtime();
    for _ in 0..3 {
        rt.step(0.5).unwrap();
    }
    assert_eq!(counters(&mut rt), [2.5, 3.5]);
    let saved = rt.save_scene();
    let entities_then = entity_count(&mut rt);

    for _ in 0..4 {
        rt.step(0.5).unwrap();
    }
    assert_eq!(counters(&mut rt), [4.5, 5.5]);

    rt.load_scene(saved).unwrap();
    assert_eq!(counters(&mut rt), [2.5, 3.5]);
    assert_eq!(others(&mut rt), [5]);
    assert_eq!(
        entity_count(&mut rt),
        entities_then,
        "no entity leaked or lost"
    );
    // The game goes on from the loaded state.
    rt.step(0.5).unwrap();
    assert_eq!(counters(&mut rt), [3.0, 4.0]);
}

#[test]
fn load_keeps_resources_and_does_not_touch_time() {
    let mut rt = runtime();
    rt.step(1.0).unwrap();
    let saved = rt.save_scene();
    rt.step(1.0).unwrap();
    rt.load_scene(saved).unwrap();
    // Time is a resource, not part of the scene.
    assert_eq!(rt.world().resource::<Time>().elapsed_seconds(), 2.0);
    rt.step(1.0).unwrap();
}

#[test]
fn scene_goes_through_ron_into_a_fresh_runtime() {
    let mut a = runtime();
    a.step(0.25).unwrap();
    a.step(0.25).unwrap();
    let text = a.save_scene().to_ron().unwrap();

    let mut b = runtime();
    b.load_scene(Scene::from_ron(&text).unwrap()).unwrap();
    assert_eq!(counters(&mut b), counters(&mut a));
    assert_eq!(counters(&mut b), [1.5, 2.5]);
}

#[test]
fn engine_components_and_parent_links_survive() {
    let mut rt = runtime();
    let saved = rt.save_scene();
    rt.load_scene(saved).unwrap();

    let mut q = rt.world_mut().query::<(&Transform, &Sprite, &ChildOf)>();
    let (t, s, parent) = q.iter(rt.world()).next().expect("the child with a sprite");
    assert_eq!(t.translation.to_array(), [1.0, 2.0, 3.0]);
    assert_eq!(
        (s.texture.as_str(), s.columns, s.rows, s.index, s.flip_x),
        ("a.png", 4, 2, 3, true)
    );
    let parent = parent.0;
    assert!(
        rt.world()
            .get::<DynamicComponent>(parent)
            .and_then(|d| d.get("Counter"))
            .is_some(),
        "the parent is the entity with Counter 2.0"
    );
}

#[test]
fn a_scene_with_an_unknown_dynamic_component_is_refused_and_the_world_is_untouched() {
    let mut rt = runtime();
    rt.step(0.5).unwrap();
    let before = counters(&mut rt);
    let entities = entity_count(&mut rt);
    let bad = Scene::from_ron(
        r#"(entities: [
          (id: 0, components: {}, dynamic: {"Counter": {"v": 9.0}}),
          (id: 1, components: {}, dynamic: {"Nope": {"x": 1}}),
        ])"#,
    )
    .unwrap();
    let err = rt.load_scene(bad).unwrap_err();
    assert!(format!("{err:#}").contains("Nope"), "{err:#}");
    assert_eq!(counters(&mut rt), before);
    assert_eq!(
        entity_count(&mut rt),
        entities,
        "half-spawned entities are removed again"
    );
}

#[test]
fn loading_an_empty_scene_clears_the_world_content() {
    let mut rt = runtime();
    rt.load_scene(Scene::default()).unwrap();
    assert!(counters(&mut rt).is_empty());
    rt.step(0.5).unwrap();
}

#[test]
fn save_then_load_with_an_unregistered_parent_entity_does_not_panic() {
    let mut rt = runtime();
    // A bare entity (nothing the registry knows) with a scene entity under it.
    let bare = rt.world_mut().spawn_empty().id();
    let child = rt.world_mut().spawn(Transform::default()).id();
    rt.world_mut().entity_mut(child).insert(ChildOf(bare));
    let saved = rt.save_scene();
    rt.load_scene(saved).unwrap();
    assert_eq!(counters(&mut rt), [1.0, 2.0]);
}

#[test]
fn a_scene_with_a_dangling_parent_is_refused_and_the_world_is_untouched() {
    let mut rt = runtime();
    rt.step(0.5).unwrap();
    let before = counters(&mut rt);
    let entities = entity_count(&mut rt);
    let bad = Scene::from_ron(
        r#"(entities: [
          (id: 0, components: {}, dynamic: {"Counter": {"v": 9.0}}),
          (id: 1, parent: Some(99), components: {}, dynamic: {"Counter": {"v": 9.0}}),
        ])"#,
    )
    .unwrap();
    let err = rt.load_scene(bad).unwrap_err();
    assert!(format!("{err:#}").contains("99"), "{err:#}");
    assert_eq!(counters(&mut rt), before);
    assert_eq!(entity_count(&mut rt), entities);
}
