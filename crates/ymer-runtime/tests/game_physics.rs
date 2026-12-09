//! E-15: `Collider` and `RigidBody` as engine components 5 and 6 (columns, writes, spawns) and
//! the collision imports through `GameRuntime`: a snapshot of the colliders at the start of
//! the frame, placed by their `Transform` chain. WAT guests.

use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, Collider, RigidBody, Transform, Vec3};
use ymer_runtime::game_runtime::GameRuntime;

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

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A guest with one system `sys`; `body` runs per row with `$a` at the row's first column
/// (after the id). `cmds` is a command blob (count first) written after the rows.
fn guest(comps: &str, sys: &str, body: &str, cmds: &[u8]) -> Vec<u8> {
    let json = format!(r#"{{"components":[{comps}],"systems":[{sys}]}}"#);
    let tail = if cmds.is_empty() {
        "(i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))"
            .to_string()
    } else {
        format!(
            "(memory.copy (i32.add (local.get $out) (local.get $len)) (i32.const 2048) (i32.const {n}))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {n}))))",
            n = cmds.len()
        )
    };
    format!(
        r#"(module
  (import "ymer" "overlap_aabb" (func $overlap (param f32 f32 f32 f32 i32 i32) (result i32)))
  (import "ymer" "raycast" (func $ray (param f32 f32 f32 f32 f32 i32) (result i32)))
  (import "ymer" "move_aabb" (func $move (param f32 f32 f32 f32 f32 f32 i32) (result i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{cmds_esc}")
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
    (local $out i32) (local $i i32) (local $n i32) (local $a i32) (local $stride i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 1024))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (if (i32.gt_u (local.get $n) (i32.const 0))
      (then (local.set $stride (i32.div_u (i32.sub (local.get $len) (i32.const 4)) (local.get $n)))))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (local.get $stride)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    {tail}))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        cmds_esc = esc(cmds),
    )
    .into_bytes()
}

const ID: &str = "rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)";

/// A floor (top at y = 0, x from -10 to 10), a crate body at (1.5, 0.5) and, with `probe`,
/// a probe entity.
fn level(probe: bool) -> String {
    let probe = if probe {
        r#"(id: 4, components: {}, dynamic: {"Probe": {}}),"#
    } else {
        ""
    };
    format!(
        r#"(entities: [
  (id: 1, components: {{"Transform": (translation: (0.0, -1.0, 0.0), {ID}),
    "Collider": (half_extents: (10.0, 1.0, 1.0))}}),
  (id: 2, components: {{"Transform": (translation: (1.0, 0.0, 0.0), {ID})}}),
  (id: 3, parent: Some(2), components: {{"Transform": (translation: (0.5, 0.5, 0.0), {ID}),
    "Collider": (half_extents: (0.5, 0.5, 0.5)), "RigidBody": (velocity: (0.0, 0.0, 0.0), gravity_scale: 0.0)}}),
  {probe}
])"#
    )
}

fn runtime(scene: &str, wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Phys", module: "game.wasm", start_scene: "s.scene")"#
            .to_vec(),
    );
    files.insert("s.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

fn find<C: Component>(rt: &mut GameRuntime) -> Vec<Entity> {
    let mut q = rt.world_mut().query_filtered::<Entity, With<C>>();
    q.iter(rt.world()).collect()
}

// Collider: half_extents 0, offset 12 (24 bytes). RigidBody: velocity 0, gravity_scale 12,
// grounded 16 (20 bytes).

#[test]
fn a_module_reads_and_writes_colliders_and_bodies() {
    // Every row: velocity.x = half_extents.x * 10, the collider grows to half 2.
    let body = "(f32.store (i32.add (local.get $a) (i32.const 24))
                  (f32.mul (f32.load (local.get $a)) (f32.const 10)))
                (f32.store (local.get $a) (f32.const 2))";
    let wasm = guest(
        "",
        r#"{"id":0,"name":"push","reads":["Collider"],"writes":["Collider","RigidBody"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(&level(false), wasm);
    rt.step(0.016).unwrap();
    let body = find::<RigidBody>(&mut rt)[0];
    let w = rt.world();
    assert_eq!(w.get::<RigidBody>(body).unwrap().velocity.x, 5.0);
    assert_eq!(w.get::<Collider>(body).unwrap().half_extents.x, 2.0);
    // The floor has no RigidBody, so it is not in the rows and keeps its collider.
    let floors: Vec<_> = find::<Collider>(&mut rt)
        .into_iter()
        .filter(|e| rt.world().get::<RigidBody>(*e).is_none())
        .collect();
    assert_eq!(
        rt.world()
            .get::<Collider>(floors[0])
            .unwrap()
            .half_extents
            .x,
        10.0
    );
}

#[test]
fn a_negative_or_non_finite_half_extent_fails_the_system() {
    let wasm = guest(
        "",
        r#"{"id":0,"name":"bad","reads":[],"writes":["Collider"]}"#,
        "(f32.store (i32.add (local.get $a) (i32.const 4)) (f32.const -1))",
        &[],
    );
    let mut rt = runtime(&level(false), wasm);
    let err = format!("{:#}", rt.step(0.016).unwrap_err());
    assert!(
        err.contains("Collider") && err.contains("half_extents"),
        "{err}"
    );
}

#[test]
fn a_spawn_may_carry_a_collider_and_a_body() {
    let mut cmds = Vec::new();
    for w in [1u32, 2, 3, 0x8000_0000] {
        cmds.extend_from_slice(&w.to_le_bytes());
    }
    fn put(cmds: &mut Vec<u8>, v: &[f32]) {
        cmds.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    }
    put(
        &mut cmds,
        &[5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    cmds.extend_from_slice(&0x8000_0005u32.to_le_bytes());
    put(&mut cmds, &[0.25, 0.25, 0.25, 0.0, 0.0, 0.0]);
    cmds.extend_from_slice(&0x8000_0006u32.to_le_bytes());
    put(&mut cmds, &[1.0, 2.0, 0.0, 0.5]);
    cmds.extend_from_slice(&0u32.to_le_bytes()); // grounded
    let wasm = guest(
        "",
        r#"{"id":0,"name":"spawn","reads":[],"writes":[]}"#,
        "",
        &cmds,
    );
    let mut rt = runtime("(entities: [])", wasm);
    rt.step(0.016).unwrap();
    let bodies = find::<RigidBody>(&mut rt);
    assert_eq!(bodies.len(), 1);
    let w = rt.world();
    let rb = w.get::<RigidBody>(bodies[0]).unwrap();
    assert_eq!(
        (rb.velocity, rb.gravity_scale),
        (Vec3::new(1.0, 2.0, 0.0), 0.5)
    );
    assert_eq!(
        w.get::<Collider>(bodies[0]).unwrap().half_extents,
        Vec3::splat(0.25)
    );
    assert_eq!(w.get::<Transform>(bodies[0]).unwrap().translation.x, 5.0);
}

/// Probe slots (i32): 0 overlap count around the crate, 1 its first id, 2 raycast down from
/// (1.5, 5) entity, 3 its distance x 100, 4 move contacts, 5 moved x x 100, 6 raycast down from
/// (-5, 5) entity, 7 overlap with a NaN (invalid).
const PROBE: &str = r#"{"name":"Probe","fields":[{"name":"v","type":"i32x8"}],"default":{}}"#;
const PROBE_BODY: &str = "
    (i32.store (local.get $a) (call $overlap (f32.const 1.5) (f32.const 0.5) (f32.const 0.4) (f32.const 0.4) (i32.const 3000) (i32.const 64)))
    (i32.store (i32.add (local.get $a) (i32.const 4)) (i32.load (i32.const 3000)))
    (i32.store (i32.add (local.get $a) (i32.const 8)) (call $ray (f32.const 1.5) (f32.const 5) (f32.const 0) (f32.const -1) (f32.const 100) (i32.const 3100)))
    (i32.store (i32.add (local.get $a) (i32.const 12)) (i32.trunc_f32_s (f32.mul (f32.load (i32.const 3104)) (f32.const 100))))
    (i32.store (i32.add (local.get $a) (i32.const 16)) (call $move (f32.const -3) (f32.const 2) (f32.const 0.5) (f32.const 0.5) (f32.const 10) (f32.const -5) (i32.const 3200)))
    (i32.store (i32.add (local.get $a) (i32.const 20)) (i32.trunc_f32_s (f32.mul (f32.load (i32.const 3200)) (f32.const 100))))
    (i32.store (i32.add (local.get $a) (i32.const 24)) (call $ray (f32.const -5) (f32.const 5) (f32.const 0) (f32.const -1) (f32.const 100) (i32.const 3100)))
    (i32.store (i32.add (local.get $a) (i32.const 28)) (call $overlap (f32.const nan) (f32.const 0) (f32.const 1) (f32.const 1) (i32.const 3000) (i32.const 64)))";

fn probe_slots(rt: &mut GameRuntime) -> Vec<i32> {
    use ymer_scene::{DynamicComponent, DynamicValue};
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q
        .iter(rt.world())
        .find(|d| d.get("Probe").is_some())
        .unwrap();
    match dc.get("Probe").unwrap().get("v") {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_queries_see_the_colliders_where_their_transform_chain_puts_them() {
    let wasm = guest(
        PROBE,
        r#"{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}"#,
        PROBE_BODY,
        &[],
    );
    let mut rt = runtime(&level(true), wasm);
    rt.step(0.016).unwrap();
    let crate_ = find::<RigidBody>(&mut rt)[0];
    let crate_id = rt.entity_id(crate_) as i32;
    let floor = find::<Collider>(&mut rt)
        .into_iter()
        .find(|e| *e != crate_)
        .unwrap();
    let floor_id = rt.entity_id(floor) as i32;
    let v = probe_slots(&mut rt);
    assert_eq!(
        (v[0], v[1]),
        (1, crate_id),
        "the crate is at (1.5, 0.5) through its parent"
    );
    assert_eq!(
        (v[2], v[3]),
        (crate_id, 400),
        "the ray hits the crate's top at y = 1"
    );
    // A body is not an obstacle for move_aabb (only static geometry is, as in the physics):
    // the box slides along the floor through the crate.
    assert_eq!(v[4] as u32, ymer_script::CONTACT_DOWN);
    assert_eq!(v[5], 700);
    assert_eq!(v[6], floor_id);
    assert_eq!(v[7], -3);

    let world = rt.collision_world();
    assert_eq!(world.len(), 2);
    assert_eq!(world.overlap([1.5, 0.5], [0.4, 0.4]), vec![crate_id as u32]);
}

#[test]
fn colliders_spawned_or_moved_during_a_frame_count_from_the_next_frame() {
    // The probe runs; then the test moves the crate far away. The snapshot of this frame was
    // taken at its start, so the change shows up in the next frame only.
    let wasm = guest(
        PROBE,
        r#"{"id":0,"name":"probe","reads":["Probe"],"writes":["Probe"]}"#,
        PROBE_BODY,
        &[],
    );
    let mut rt = runtime(&level(true), wasm);
    rt.step(0.016).unwrap();
    assert_eq!(probe_slots(&mut rt)[0], 1);
    let crate_ = find::<RigidBody>(&mut rt)[0];
    rt.world_mut()
        .get_mut::<Transform>(crate_)
        .unwrap()
        .translation
        .x = 50.0;
    rt.step(0.016).unwrap();
    assert_eq!(probe_slots(&mut rt)[0], 0);
}
