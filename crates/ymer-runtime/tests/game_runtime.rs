use std::collections::HashMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, ConsoleLog, LogLevel};
use ymer_runtime::game_runtime::{GameRuntime, codec};
use ymer_scene::{DynamicComponent, DynamicValue};
use ymer_script::ComponentDesc;

// ------------------------------------------------------------ hjälpmedel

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
    name: "Toy",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const SCENE: &str = r#"(entities: [
  (id: 0, components: {}, dynamic: {"Counter": {"v": 1.0}}),
  (id: 1, components: {}, dynamic: {"Counter": {"v": 2.0}}),
  (id: 2, components: {}, dynamic: {"Other": {"n": 5}}),
])"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// JSON-beskrivning med komponenterna Counter och Other och ett system (id 0) över Counter.
fn desc() -> String {
    r#"{"components":[
 {"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}},
 {"name":"Other","fields":[{"name":"n","type":"u32"}],"default":{"n":0}}],
 "systems":[{"id":0,"name":"sys","reads":["Counter"],"writes":["Counter"]}]}"#
        .replace('\n', "")
}

fn guest(run: &str) -> Vec<u8> {
    let json = desc();
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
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
    (local $out i32) (local $i i32) (local $n i32) (local $a i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 64))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    {run}))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

/// Loop över alla rader; `body` får `$a` = adress till radens f32.
fn per_row(body: &str) -> String {
    format!(
        r#"(local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))"#
    )
}

/// Returnerar rows + `extra` bytes (kommandon skrivna vid `out+len`).
fn ret(extra: u32) -> String {
    format!(
        "(i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {extra}))))"
    )
}

fn store_at(offset: u32, value: &str) -> String {
    format!(
        "(i32.store (i32.add (local.get $out) (i32.add (local.get $len) (i32.const {offset}))) (i32.const {value}))"
    )
}

fn inc_module() -> Vec<u8> {
    let run = format!(
        "{}\n{}\n{}",
        per_row("(f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))"),
        store_at(0, "0"),
        ret(4)
    );
    guest(&run)
}

/// Sätter varje Counter.v till antalet rader modulen fick.
fn count_module() -> Vec<u8> {
    let run = format!(
        "{}\n{}\n{}",
        per_row("(f32.store (local.get $a) (f32.convert_i32_u (local.get $n)))"),
        store_at(0, "0"),
        ret(4)
    );
    guest(&run)
}

fn despawn_module(handle: u32) -> Vec<u8> {
    let run = format!(
        "{}\n{}\n{}\n{}\n{}",
        store_at(0, "1"),
        store_at(4, "1"),
        store_at(8, &handle.to_string()),
        "",
        ret(12)
    );
    guest(&run)
}

/// Spawnar en entitet med Counter.v = 42.0.
fn spawn_module() -> Vec<u8> {
    let run = format!(
        "{}\n{}\n{}\n{}\n(f32.store (i32.add (local.get $out) (i32.add (local.get $len) (i32.const 16))) (f32.const 42.0))\n{}",
        store_at(0, "1"),
        store_at(4, "2"),
        store_at(8, "1"),
        store_at(12, "0"),
        ret(20)
    );
    guest(&run)
}

/// Loggar "hello" på nivå `level` och gör ingenting annat.
fn log_module(level: u32) -> Vec<u8> {
    let run = format!(
        "(call $log (i32.const {level}) (i32.const 3000) (i32.const 5))\n{}\n{}",
        store_at(0, "0"),
        ret(4)
    );
    guest(&run)
}

fn source(wasm: Option<Vec<u8>>) -> MemSource {
    let mut files = HashMap::new();
    files.insert("game.ron".to_string(), GAME_RON.as_bytes().to_vec());
    files.insert("scenes/main.scene".to_string(), SCENE.as_bytes().to_vec());
    if let Some(wasm) = wasm {
        files.insert("game.wasm".to_string(), wasm);
    }
    MemSource(files)
}

fn runtime(wasm: Vec<u8>) -> GameRuntime {
    GameRuntime::load(Arc::new(source(Some(wasm)))).unwrap()
}

fn load_err(src: MemSource) -> String {
    match GameRuntime::load(Arc::new(src)) {
        Ok(_) => panic!("load borde ha misslyckats"),
        Err(err) => format!("{err:#}"),
    }
}

/// Alla Counter.v i världen, sorterade.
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

fn log_lines(rt: &GameRuntime) -> Vec<(LogLevel, String)> {
    rt.world()
        .resource::<ConsoleLog>()
        .entries()
        .map(|e| (e.level, e.message.clone()))
        .collect()
}

// ------------------------------------------------------------ laddning

#[test]
fn loads_and_spawns_the_start_scene() {
    let mut rt = runtime(inc_module());
    assert_eq!(rt.manifest().name, "Toy");
    assert_eq!(rt.module().description().systems.len(), 1);
    assert!(rt.registry().get("Counter").is_some());
    assert!(rt.registry().get("Camera").is_some(), "inbyggda typer");
    assert_eq!(counters(&mut rt), vec![1.0, 2.0]);
}

#[test]
fn load_fails_clearly_without_game_ron() {
    let mut src = source(Some(inc_module()));
    src.0.remove("game.ron");
    assert!(load_err(src).contains("game.ron"));
}

#[test]
fn load_fails_clearly_without_module() {
    let err = load_err(source(None));
    assert!(err.contains("game.wasm"), "{err}");
}

#[test]
fn load_fails_clearly_without_start_scene() {
    let mut src = source(Some(inc_module()));
    src.0.remove("scenes/main.scene");
    let err = load_err(src);
    assert!(err.contains("scenes/main.scene"), "{err}");
}

// ------------------------------------------------------------ step

#[test]
fn system_increments_a_float_in_place() {
    let mut rt = runtime(inc_module());
    rt.step(0.5).unwrap();
    assert_eq!(counters(&mut rt), vec![1.5, 2.5]);
    rt.step(0.5).unwrap();
    assert_eq!(counters(&mut rt), vec![2.0, 3.0]);
}

#[test]
fn entities_without_the_component_are_not_passed() {
    let mut rt = runtime(count_module());
    rt.step(0.0).unwrap();
    // Två av tre entiteter har Counter.
    assert_eq!(counters(&mut rt), vec![2.0, 2.0]);
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let other = q
        .iter(rt.world())
        .find(|dc| dc.get("Other").is_some())
        .unwrap();
    assert!(other.get("Counter").is_none());
}

#[test]
fn system_can_despawn_an_entity_by_handle() {
    // Id:n delas ut från 1 i den ordning entiteterna först når modulen; rows sorteras på
    // Entity, så id 1 är Counter-entiteten med lägst Entity.
    let mut rt = runtime(despawn_module(1));
    let lowest = {
        let mut q = rt.world_mut().query::<(Entity, &DynamicComponent)>();
        let mut with: Vec<_> = q
            .iter(rt.world())
            .filter(|(_, dc)| dc.get("Counter").is_some())
            .map(|(e, _)| e)
            .collect();
        with.sort();
        with[0]
    };
    rt.step(0.0).unwrap();
    assert!(
        rt.world().get_entity(lowest).is_err(),
        "id 1 ska vara borta"
    );
    assert_eq!(counters(&mut rt).len(), 1);
}

#[test]
fn system_can_spawn_an_entity() {
    let mut rt = runtime(spawn_module());
    rt.step(0.0).unwrap();
    assert_eq!(counters(&mut rt), vec![1.0, 2.0, 42.0]);
}

#[test]
fn module_logs_reach_the_console() {
    for (level, expected) in [
        (0, LogLevel::Error),
        (1, LogLevel::Warn),
        (2, LogLevel::Info),
        (3, LogLevel::Log),
    ] {
        let mut rt = runtime(log_module(level));
        rt.step(0.0).unwrap();
        assert_eq!(log_lines(&rt), vec![(expected, "hello".to_string())]);
    }
}

#[test]
fn out_of_range_handle_is_an_error_and_changes_nothing() {
    let mut rt = runtime(despawn_module(99));
    let err = rt.step(0.0).unwrap_err();
    assert!(format!("{err:#}").contains("99"), "{err:#}");
    assert_eq!(counters(&mut rt), vec![1.0, 2.0]);
}

// ------------------------------------------------------------ codec

fn comp(json: &str) -> ComponentDesc {
    serde_json::from_str(json).unwrap()
}

#[test]
fn codec_round_trips_every_field_type() {
    let desc = comp(
        r#"{"name":"All","fields":[
        {"name":"a","type":"f32"},{"name":"b","type":"i32"},{"name":"c","type":"u32"},
        {"name":"d","type":"bool"},{"name":"e","type":"f32x3"},{"name":"f","type":"i32x2"},
        {"name":"g","type":"u32x4"}],"default":{}}"#,
    );
    let mut fields = ymer_scene::DynamicFields::default();
    fields.set("a", DynamicValue::F32(1.5));
    fields.set("b", DynamicValue::I32(-7));
    fields.set("c", DynamicValue::U32(u32::MAX));
    fields.set("d", DynamicValue::Bool(true));
    fields.set("e", DynamicValue::F32s(vec![1.0, 2.0, 3.0]));
    fields.set("f", DynamicValue::I32s(vec![-1, 2]));
    fields.set("g", DynamicValue::U32s(vec![1, 2, 3, 4]));

    let mut bytes = Vec::new();
    codec::encode_component(&desc, &fields, &mut bytes).unwrap();
    assert_eq!(bytes.len(), desc.size_bytes());
    assert_eq!(&bytes[..4], &1.5f32.to_le_bytes());
    assert_eq!(codec::decode_component(&desc, &bytes).unwrap(), fields);
}

#[test]
fn codec_rejects_bad_input_without_panicking() {
    let desc = comp(r#"{"name":"P","fields":[{"name":"p","type":"f32x3"}],"default":{}}"#);
    // Fel längd på bytes.
    assert!(codec::decode_component(&desc, &[0; 8]).is_err());
    // Fält saknas.
    let mut out = Vec::new();
    assert!(codec::encode_component(&desc, &Default::default(), &mut out).is_err());
    // Fel variant / fel arraylängd.
    let mut f = ymer_scene::DynamicFields::default();
    f.set("p", DynamicValue::F32s(vec![1.0]));
    assert!(codec::encode_component(&desc, &f, &mut out).is_err());
    f.set("p", DynamicValue::F32(1.0));
    assert!(codec::encode_component(&desc, &f, &mut out).is_err());
}
