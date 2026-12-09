use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{Command, FieldType, GameModule, Limits, Scalar};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[
 {"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}},
 {"name":"Pos","fields":[{"name":"p","type":"f32x3"},{"name":"on","type":"bool"}],"default":{"p":[0,0,0],"on":false}}],
 "systems":[{"id":0,"name":"inc","reads":["Counter"],"writes":["Counter"]},
            {"id":1,"name":"two","reads":["Counter"],"writes":["Pos","Counter"]}]}"#;

/// Bygger en toy-modul. `run` är kroppen i ymer_run_system (params $id $dt $ptr $len, result i64).
/// Data: JSON vid 1024, `blob` vid 2048, "hello" vid 3000. Bump-allokator från 4096.
fn guest(version: u32, json: &str, blob: &[u8], run: &str) -> Vec<u8> {
    format!(
        r#"(module
  (import "ymer" "log" (func $log (param i32 i32 i32)))
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (data (i32.const 3000) "hello")
  (func (export "ymer_abi_version") (result i32) (i32.const {version}))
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
    {run}))"#,
        json = esc(json.as_bytes()),
        blob = esc(blob),
        jlen = json.len(),
    )
    .into_bytes()
}

fn blob_guest(blob: &[u8]) -> GameModule {
    let run = format!(
        "(i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {}))",
        blob.len()
    );
    GameModule::load(&guest(1, DESC, blob, &run)).unwrap()
}

fn empty_rows() -> Vec<u8> {
    RowsBuilder::new().finish()
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn inc_guest() -> Vec<u8> {
    // Kopierar rows till ny buffert, lägger dt på varje f32, command_count = 0.
    let run = r#"
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 4))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))"#;
    guest(1, DESC, &[], run)
}

#[test]
fn version_mismatch_is_clear_error() {
    let err = GameModule::load(&guest(2, DESC, &[], "(i64.const 0)"))
        .err()
        .unwrap();
    let msg = format!("{err:#}");
    assert!(msg.contains("ABI-version 2"), "{msg}");
}

#[test]
fn describe_is_parsed() {
    let m = GameModule::load(&inc_guest()).unwrap();
    let d = m.description();
    assert_eq!(d.components.len(), 2);
    assert_eq!(d.components[0].size_bytes(), 4);
    assert_eq!(d.components[1].size_bytes(), 16);
    assert_eq!(
        d.components[1].fields[0].ty,
        FieldType::Array(Scalar::F32, 3)
    );
    assert_eq!(
        d.components[1].fields[1].ty,
        FieldType::Scalar(Scalar::Bool)
    );
    assert_eq!(d.components[1].default["on"], serde_json::json!(false));
    assert_eq!(d.systems[1].writes, vec!["Pos", "Counter"]);
    // kolumnordning: reads, sedan writes som inte redan finns
    let cols = d.system_columns(&d.systems[1]).unwrap();
    assert_eq!(cols, vec![0, 1]);
    assert_eq!(d.row_size(&d.systems[1]).unwrap(), 4 + 4 + 16);
}

#[test]
fn bad_description_rejected() {
    let bad_ty = r#"{"components":[{"name":"A","fields":[{"name":"x","type":"f64"}],"default":{}}],"systems":[]}"#;
    let e = GameModule::load(&guest(1, bad_ty, &[], "(i64.const 0)"))
        .err()
        .unwrap();
    assert!(format!("{e:#}").contains("f64"), "{e:#}");
    let bad_len = r#"{"components":[{"name":"A","fields":[{"name":"x","type":"f32x17"}],"default":{}}],"systems":[]}"#;
    assert!(GameModule::load(&guest(1, bad_len, &[], "(i64.const 0)")).is_err());
    let bad_sys =
        r#"{"components":[],"systems":[{"id":0,"name":"s","reads":["Nope"],"writes":[]}]}"#;
    let e = GameModule::load(&guest(1, bad_sys, &[], "(i64.const 0)"))
        .err()
        .unwrap();
    assert!(format!("{e:#}").contains("Nope"), "{e:#}");
    assert!(GameModule::load(&guest(1, "not json", &[], "(i64.const 0)")).is_err());
}

#[test]
fn system_increments_float_in_place() {
    let mut m = GameModule::load(&inc_guest()).unwrap();
    let mut b = RowsBuilder::new();
    b.push(10, &1.0f32.to_le_bytes()).unwrap();
    b.push(11, &5.0f32.to_le_bytes()).unwrap();
    let rows = b.finish();
    let out = m.run_system(0, 0.5, &rows).unwrap();
    assert!(out.commands.is_empty());
    let parsed = parse_rows(&out.rows, 4).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, 10);
    assert_eq!(f32::from_le_bytes(parsed[0].1.try_into().unwrap()), 1.5);
    assert_eq!(parsed[1].0, 11);
    assert_eq!(f32::from_le_bytes(parsed[1].1.try_into().unwrap()), 5.5);
    // flera anrop i rad fungerar
    m.run_system(0, 0.5, &rows).unwrap();
}

#[test]
fn unknown_system_id_is_error() {
    let mut m = GameModule::load(&inc_guest()).unwrap();
    assert!(m.run_system(99, 0.0, &empty_rows()).is_err());
}

#[test]
fn despawn_and_spawn_commands() {
    let mut blob = u32s(&[0]); // tom rows-del
    let mut cmds = u32s(&[2]); // två kommandon
    cmds.extend(u32s(&[1, 7])); // despawn 7
    cmds.extend(u32s(&[2, 2, 0])); // spawn, 2 komponenter, index 0
    cmds.extend(1.5f32.to_le_bytes());
    cmds.extend(u32s(&[1])); // index 1 (16 byte)
    cmds.extend((0..16u8).collect::<Vec<_>>());
    blob.extend(cmds);
    let mut m = blob_guest(&blob);
    let out = m.run_system(0, 0.0, &empty_rows()).unwrap();
    assert_eq!(out.rows, empty_rows());
    assert_eq!(
        out.commands,
        vec![
            Command::Despawn { entity: 7 },
            Command::Spawn {
                token: None,
                components: vec![(0, 1.5f32.to_le_bytes().to_vec()), (1, (0..16u8).collect()),]
            }
        ]
    );
}

#[test]
fn malformed_output_rejected() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("för kort rows", vec![0, 0]),
        ("saknar command_count", u32s(&[0])),
        ("count för stort", [u32s(&[0]), u32s(&[5])].concat()),
        (
            "okänd kind",
            [u32s(&[0]), u32s(&[1]), u32s(&[9, 0])].concat(),
        ),
        (
            "trunkerad despawn",
            [u32s(&[0]), u32s(&[1]), u32s(&[1])].concat(),
        ),
        (
            "trunkerad spawn-komponent",
            [u32s(&[0]), u32s(&[1]), u32s(&[2, 1, 1]), vec![1, 2, 3]].concat(),
        ),
        (
            "okänt komponentindex",
            [u32s(&[0]), u32s(&[1]), u32s(&[2, 1, 9]), vec![0; 4]].concat(),
        ),
        (
            "överflödiga bytes",
            [u32s(&[0]), u32s(&[0]), vec![1, 2]].concat(),
        ),
    ];
    for (name, blob) in cases {
        let mut m = blob_guest(&blob);
        assert!(m.run_system(0, 0.0, &empty_rows()).is_err(), "{name}");
    }
}

#[test]
fn pointer_outside_memory_rejected() {
    // 2 sidor = 131072 byte; peka utanför
    let run = "(i64.or (i64.shl (i64.const 131000) (i64.const 32)) (i64.const 5000))";
    let mut m = GameModule::load(&guest(1, DESC, &[], run)).unwrap();
    assert!(m.run_system(0, 0.0, &empty_rows()).is_err());
}

#[test]
fn infinite_loop_hits_fuel_limit() {
    let run = "(loop $l (br $l)) (i64.const 0)";
    let limits = Limits {
        fuel: 100_000,
        ..Limits::default()
    };
    let mut m = GameModule::load_with_limits(&guest(1, DESC, &[], run), limits).unwrap();
    let err = m.run_system(0, 0.0, &empty_rows()).err().unwrap();
    assert!(format!("{err:#}").contains("bränsle"), "{err:#}");
    // fuel fylls på per anrop: nästa anrop felar på samma sätt, hänger inte
    assert!(m.run_system(0, 0.0, &empty_rows()).is_err());
}

#[test]
fn log_import_collected() {
    let run = r#"(call $log (i32.const 2) (i32.const 3000) (i32.const 5))
                 (call $log (i32.const 0) (i32.const 3000) (i32.const 2))
                 (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const 8))"#;
    let blob = [u32s(&[0]), u32s(&[0])].concat();
    let mut m = GameModule::load(&guest(1, DESC, &blob, run)).unwrap();
    let out = m.run_system(0, 0.0, &empty_rows()).unwrap();
    assert!(out.commands.is_empty());
    let logs = m.take_logs();
    assert_eq!(logs.len(), 2);
    assert_eq!((logs[0].level, logs[0].text.as_str()), (2, "hello"));
    assert_eq!((logs[1].level, logs[1].text.as_str()), (0, "he"));
    assert!(m.take_logs().is_empty());
}

#[test]
fn rows_helpers() {
    let mut b = RowsBuilder::new();
    assert!(b.is_empty());
    b.push(1, &[1, 2]).unwrap();
    assert!(b.push(2, &[1]).is_err());
    b.push(3, &[3, 4]).unwrap();
    let blob = b.finish();
    assert_eq!(
        parse_rows(&blob, 2).unwrap(),
        vec![(1, &[1u8, 2][..]), (3, &[3u8, 4][..])]
    );
    assert!(parse_rows(&blob, 3).is_err());
    assert!(parse_rows(&blob[..3], 2).is_err());
    assert!(parse_rows(&u32s(&[u32::MAX]), usize::MAX).is_err());
}

#[test]
fn component_public_flag_defaults_to_false_and_round_trips() {
    use ymer_script::Description;
    let d = Description::from_json(
        br#"{"components":[
        {"name":"A","fields":[{"name":"v","type":"f32"}],"public":true},
        {"name":"B","fields":[{"name":"v","type":"f32"}]}]}"#,
    )
    .unwrap();
    assert!(d.components[0].public);
    assert!(!d.components[1].public);
    let json = serde_json::to_value(&d.components[1]).unwrap();
    assert!(json.get("public").is_none(), "a false flag is not written");
    assert_eq!(
        serde_json::to_value(&d.components[0]).unwrap()["public"],
        true
    );
}
