//! E-8: spawn med token; `ymer_spawned(token, entity)` rapporterar id:t direkt efter systemet.

#[path = "support/recorder.rs"]
mod support;

use std::collections::HashMap;
use std::sync::Arc;

use support::{GAME_RON, MemSource, Recorded, Script, module, runtime, u32s};
use ymer_runtime::game_runtime::GameRuntime;

const SCENE: &str = r#"(entities: [(id: 0, components: {}, dynamic: {"Hp": {"v": 1.0}})])"#;

const DESC: &str = r#"{"components":[{"name":"Hp","fields":[{"name":"v","type":"f32"}]}],
 "systems":[{"id":0,"name":"spawner","reads":[],"writes":[]},
            {"id":1,"name":"reader","reads":["Hp"],"writes":[]}]}"#;

/// Kind 3: token, en komponent (Hp = v).
fn spawn_cmd(token: u32, v: f32) -> Vec<u32> {
    vec![3, token, 1, 0, v.to_bits()]
}

/// `(id, v)` per rad i en Hp-blob.
fn hp_rows(blob: &[u8]) -> Vec<(u32, f32)> {
    let w = u32s(blob);
    (0..w[0] as usize)
        .map(|r| (w[1 + 2 * r], f32::from_bits(w[2 + 2 * r])))
        .collect()
}

#[test]
fn the_module_learns_the_id_of_each_tokened_spawn() {
    let mut words = vec![3];
    words.extend(spawn_cmd(77, 5.0));
    words.extend([2, 1, 0, 6.0f32.to_bits()]); // kind 2: ingen token
    words.extend(spawn_cmd(78, 7.0));
    let script = Script::default().commands(&words);
    let (mut rt, rec) = runtime(DESC, &[(0, script)], SCENE);
    rt.step(0.0).unwrap();

    let spawned = rec.spawned();
    assert_eq!(
        spawned.iter().map(|p| p.0).collect::<Vec<_>>(),
        vec![77, 78]
    );
    // Systemet efter (samma bildruta) ser entiteterna med just de id:na.
    let rows = hp_rows(&rec.input(1));
    let id_of = |v: f32| rows.iter().find(|r| r.1 == v).unwrap().0;
    assert_eq!(spawned[0].1, id_of(5.0));
    assert_eq!(spawned[1].1, id_of(7.0));
    assert!(spawned[0].1 != 0 && spawned[0].1 != spawned[1].1);
}

#[test]
fn the_reported_id_stays_valid_in_later_frames() {
    let mut words = vec![1];
    words.extend(spawn_cmd(5, 9.0));
    let (mut rt, rec) = runtime(DESC, &[(0, Script::default().commands(&words))], SCENE);
    rt.step(0.0).unwrap();
    let id = rec.spawned()[0].1;
    rt.step(0.0).unwrap();
    let rows = hp_rows(&rec.input(1));
    assert!(rows.iter().filter(|r| r.1 == 9.0).any(|r| r.0 == id));
}

#[test]
fn a_module_without_the_callback_may_still_use_kind_3() {
    let mut words = vec![1];
    words.extend(spawn_cmd(5, 9.0));
    let wasm = String::from_utf8(module(DESC, &[(0, Script::default().commands(&words))]))
        .unwrap()
        .replace(r#"(export "ymer_spawned")"#, "");
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), SCENE.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm.into_bytes());
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).unwrap();
    let rec = Recorded::default();
    rt.set_storage(Box::new(rec.clone()));
    rt.step(0.0).unwrap();
    assert!(rec.spawned().is_empty());
    assert_eq!(hp_rows(&rec.input(1)).len(), 2);
}
