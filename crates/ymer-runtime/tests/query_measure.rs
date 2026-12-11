//! E-33 measurement: what the module's queries cost per frame in a big world with few hits.
//! 3 000 entities (2 940 tiles with `Transform`, `Sprite` and a module component `Tile`, the
//! rest spread over five rarer module components) and 30 queries in 6 systems that each match
//! at most a few dozen entities. Timed, so it is `#[ignore]`d; run it on purpose and copy the
//! numbers to the plan ledger:
//!
//! `cargo test -p ymer-runtime --test query_measure -- --ignored --nocapture`

#[path = "support/recorder.rs"]
mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use support::{GAME_RON, MemSource};
use ymer_runtime::game_runtime::GameRuntime;

/// A module that hands every system its rows back unchanged, without commands. Unlike the
/// recorder it reuses one buffer, so it runs for any number of frames.
fn echo_module(desc: &str) -> Vec<u8> {
    let json = desc.replace('\n', " ");
    let esc: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
    format!(
        r#"(module
  (memory (export "memory") 64)
  (data (i32.const 1024) "{esc}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param i32) (result i32) (i32.const 1048576))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {len})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        len = json.len()
    )
    .into_bytes()
}

fn runtime(desc: &str, scene: &str) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), echo_module(desc));
    GameRuntime::load(Arc::new(MemSource(files))).expect("runtime loads")
}

const T: &str =
    "(translation: (%X%, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";
const S: &str = r#"(texture: "", size: (1.0, 1.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0), columns: 1, rows: 1, index: 0, flip_x: false, flip_y: false)"#;
const RARE: [&str; 5] = ["Player", "Monster", "Door", "Exit", "Merchant"];

fn scene() -> String {
    let mut out = String::from("(entities: [\n");
    for i in 0..3000u32 {
        let t = T.replace("%X%", &format!("{:?}", i as f32));
        let dynamic = if i < 2940 {
            r#""Tile": {"v": 1.0}"#.to_string()
        } else {
            let name = RARE[(i as usize) % RARE.len()];
            format!(r#""{name}": {{"v": 2.0}}"#)
        };
        out.push_str(&format!(
            "  (id: {i}, components: {{\"Transform\": {t}, \"Sprite\": {S}}}, dynamic: {{{dynamic}}}),\n"
        ));
    }
    out.push_str("])");
    out
}

/// 6 systems with 5 queries each: every rare component once per system, read and written.
fn desc() -> String {
    let comps: Vec<String> = std::iter::once("Tile")
        .chain(RARE)
        .map(|n| format!(r#"{{"name":"{n}","fields":[{{"name":"v","type":"f32"}}]}}"#))
        .collect();
    let systems: Vec<String> = (0..6)
        .map(|s| {
            let queries: Vec<String> = RARE
                .iter()
                .map(|n| {
                    format!(r#"{{"name":"{n}","reads":["{n}","Transform"],"writes":["{n}"]}}"#)
                })
                .collect();
            format!(
                r#"{{"id":{s},"name":"s{s}","queries":[{}]}}"#,
                queries.join(",")
            )
        })
        .collect();
    format!(
        r#"{{"components":[{}],"systems":[{}]}}"#,
        comps.join(","),
        systems.join(",")
    )
}

#[test]
#[ignore = "timed; run on purpose for the E-33 ledger"]
fn thirty_queries_over_three_thousand_entities() {
    let t = Instant::now();
    let mut rt = runtime(&desc(), &scene());
    println!("laddning {:?}", t.elapsed());
    for _ in 0..20 {
        rt.step(1.0 / 60.0).unwrap();
    }
    let mut times: Vec<Duration> = (0..300)
        .map(|_| {
            let t = Instant::now();
            rt.step(1.0 / 60.0).unwrap();
            t.elapsed()
        })
        .collect();
    times.sort();
    println!(
        "E-33 mätning: 3000 entiteter, 30 frågor (60 träffar per system): step median {:?} (min {:?}, max {:?})",
        times[times.len() / 2],
        times[0],
        times[times.len() - 1]
    );
}
