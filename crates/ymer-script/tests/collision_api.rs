//! E-15 host imports (`overlap_aabb`, `raycast`, `move_aabb`), exercised by hand-written WAT
//! modules that write what the host returned into their output row.

use std::sync::{Arc, Mutex};

use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{GameModule, HostApi, RayHit};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"u32x12"}],"default":{}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "overlap_aabb" (func $overlap (param f32 f32 f32 f32 i32 i32) (result i32)))
  (import "ymer" "raycast" (func $ray (param f32 f32 f32 f32 f32 i32) (result i32)))
  (import "ymer" "move_aabb" (func $move (param f32 f32 f32 f32 f32 f32 i32) (result i32)))"#;

fn probe(body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  {IMPORTS}
  (memory (export "memory") 1)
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

fn slots(calls: &[&str]) -> String {
    calls
        .iter()
        .enumerate()
        .map(|(i, call)| {
            format!(
                "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
                i * 4
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn run(m: &mut GameModule) -> anyhow::Result<Vec<u32>> {
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let out = m.run_system(0, 0.016, &b.finish())?;
    let parsed = parse_rows(&out.rows, 48).unwrap();
    Ok(parsed[0]
        .1
        .chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
}

impl HostApi for Fake {
    fn collider_count(&self) -> usize {
        3
    }
    fn overlap_aabb(&self, center: [f32; 2], half: [f32; 2]) -> Vec<u32> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("overlap {center:?} {half:?}"));
        vec![2, 5, 9]
    }
    fn raycast(&self, origin: [f32; 2], dir: [f32; 2], max: f32) -> Option<RayHit> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("ray {origin:?} {dir:?} {max}"));
        (dir[0] > 0.0).then_some(RayHit {
            entity: 5,
            distance: 1.5,
            point: [1.5, 0.0],
            normal: [-1.0, 0.0],
        })
    }
    fn move_aabb(&self, center: [f32; 2], half: [f32; 2], delta: [f32; 2]) -> ([f32; 2], u32) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("move {center:?} {half:?} {delta:?}"));
        ([center[0] + delta[0], 0.5], 4)
    }
}

#[test]
fn collision_imports_forward_to_the_host() {
    // Slots: 0 overlap (cap 8 bytes: 2 ids), 1-2 the written ids, 3 the id past the cap
    // (untouched), 4 raycast hit, 5 its distance bits, 6 normal x bits, 7 a miss, 8 move
    // contacts, 9-10 the new position bits, 11 overlap with a size query (cap 0).
    let body = [
        "(i32.store (i32.const 3008) (i32.const 77))".to_string(),
        slots(&[
            "(call $overlap (f32.const 1) (f32.const 2) (f32.const 0.5) (f32.const 0.5) (i32.const 3000) (i32.const 8))",
            "(i32.load (i32.const 3000))",
            "(i32.load (i32.const 3004))",
            "(i32.load (i32.const 3008))",
            "(call $ray (f32.const 0) (f32.const 0) (f32.const 2) (f32.const 0) (f32.const 10) (i32.const 3100))",
            "(i32.load (i32.const 3104))",
            "(i32.load (i32.const 3116))",
            "(call $ray (f32.const 0) (f32.const 0) (f32.const -1) (f32.const 0) (f32.const 10) (i32.const 3200))",
            "(call $move (f32.const 1) (f32.const 2) (f32.const 0.5) (f32.const 0.5) (f32.const 3) (f32.const -4) (i32.const 3300))",
            "(i32.load (i32.const 3300))",
            "(i32.load (i32.const 3304))",
            "(call $overlap (f32.const 1) (f32.const 2) (f32.const 0.5) (f32.const 0.5) (i32.const 0) (i32.const 0))",
        ]),
    ]
    .join("\n");
    let mut m = GameModule::load(&probe(&body)).unwrap();
    let fake = Fake::default();
    m.set_host(Box::new(fake.clone()));
    let v = run(&mut m).unwrap();
    assert_eq!(v[0], 3, "the number of hits, even past the cap");
    assert_eq!((v[1], v[2], v[3]), (2, 5, 77), "only what fits is written");
    assert_eq!(v[4], 5);
    assert_eq!(f32::from_bits(v[5]), 1.5);
    assert_eq!(f32::from_bits(v[6]), -1.0);
    assert_eq!(v[7], 0, "a miss");
    assert_eq!(v[8], 4, "contacts");
    assert_eq!((f32::from_bits(v[9]), f32::from_bits(v[10])), (4.0, 0.5));
    assert_eq!(v[11], 3);
    let calls = fake.calls.lock().unwrap();
    assert_eq!(calls[0], "overlap [1.0, 2.0] [0.5, 0.5]");
    assert_eq!(
        calls[1], "ray [0.0, 0.0] [1.0, 0.0] 10",
        "the direction is normalized"
    );
}

#[test]
fn invalid_collision_arguments_never_reach_the_host() {
    let nan = "(f32.const nan)";
    let body = slots(&[
        &format!(
            "(call $overlap {nan} (f32.const 0) (f32.const 1) (f32.const 1) (i32.const 3000) (i32.const 64))"
        ),
        "(call $overlap (f32.const 0) (f32.const 0) (f32.const -1) (f32.const 1) (i32.const 3000) (i32.const 64))",
        "(call $ray (f32.const 0) (f32.const 0) (f32.const 0) (f32.const 0) (f32.const 10) (i32.const 3100))",
        "(call $ray (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 0) (f32.const -1) (i32.const 3100))",
        &format!(
            "(call $move (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 1) {nan} (f32.const 0) (i32.const 3300))"
        ),
        "(call $move (f32.const 0) (f32.const 0) (f32.const 1) (f32.const -1) (f32.const 0) (f32.const 0) (i32.const 3300))",
    ]);
    let mut m = GameModule::load(&probe(&body)).unwrap();
    let fake = Fake::default();
    m.set_host(Box::new(fake.clone()));
    let v = run(&mut m).unwrap();
    assert_eq!(
        v[..6],
        [-3i32 as u32, -3i32 as u32, 0, 0, -3i32 as u32, -3i32 as u32]
    );
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[test]
fn without_a_host_nothing_is_hit_and_a_move_is_free() {
    let body = slots(&[
        "(call $overlap (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 1) (i32.const 3000) (i32.const 64))",
        "(call $ray (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 0) (f32.const 10) (i32.const 3100))",
        "(call $move (f32.const 1) (f32.const 2) (f32.const 1) (f32.const 1) (f32.const 3) (f32.const 4) (i32.const 3300))",
        "(i32.load (i32.const 3300))",
        "(i32.load (i32.const 3304))",
    ]);
    let mut m = GameModule::load(&probe(&body)).unwrap();
    let v = run(&mut m).unwrap();
    assert_eq!(&v[..3], &[0, 0, 0]);
    assert_eq!((f32::from_bits(v[3]), f32::from_bits(v[4])), (4.0, 6.0));
}

#[test]
fn collision_out_pointers_outside_memory_trap() {
    for (call, name) in [
        (
            "(call $ray (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 0) (f32.const 10) (i32.const 65530))",
            "raycast",
        ),
        (
            "(call $move (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 1) (f32.const 0) (f32.const 0) (i32.const 65532))",
            "move_aabb",
        ),
        (
            "(call $overlap (f32.const 0) (f32.const 0) (f32.const 1) (f32.const 1) (i32.const 65532) (i32.const 64))",
            "overlap_aabb",
        ),
    ] {
        let mut m = GameModule::load(&probe(&slots(&[call]))).unwrap();
        m.set_host(Box::new(Fake::default()));
        let err = run(&mut m).unwrap_err();
        assert!(format!("{err:#}").contains(name), "{err:#}");
    }
}
