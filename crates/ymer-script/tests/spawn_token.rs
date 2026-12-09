//! E-8: spawn med token (kommando kind 3) och den valfria exporten `ymer_spawned`.

use ymer_script::rows::RowsBuilder;
use ymer_script::{Command, GameModule};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

const DESC: &str = r#"{"components":[{"name":"Hp","fields":[{"name":"v","type":"f32"}]}],
 "systems":[{"id":0,"name":"s","reads":["Hp"],"writes":[]}]}"#;

/// `ymer_run_system` returnerar alltid bloben vid 2048. Med `spawned` exporteras
/// `ymer_spawned(token, entity)`, som skriver entity vid 2060 och token vid 2068.
fn guest(blob: &[u8], spawned: bool) -> Vec<u8> {
    let json = DESC.replace('\n', " ");
    let export = if spawned {
        r#"(func (export "ymer_spawned") (param $t i32) (param $e i32)
    (i32.store (i32.const 2060) (local.get $e))
    (i32.store (i32.const 2068) (local.get $t)))"#
    } else {
        ""
    };
    format!(
        r#"(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{blob_esc}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64)
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {blen})))
  {export})"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        blob_esc = esc(blob),
        blen = blob.len(),
    )
    .into_bytes()
}

fn empty_rows() -> Vec<u8> {
    RowsBuilder::new().finish()
}

#[test]
fn kind_3_is_a_spawn_with_a_token() {
    let mut blob = u32s(&[0, 2]);
    blob.extend(u32s(&[3, 77, 1, 0]));
    blob.extend(2.5f32.to_le_bytes());
    blob.extend(u32s(&[2, 0]));
    let mut m = GameModule::load(&guest(&blob, false)).unwrap();
    let out = m.run_system(0, 0.0, &empty_rows()).unwrap();
    assert_eq!(
        out.commands,
        vec![
            Command::Spawn {
                token: Some(77),
                components: vec![(0, 2.5f32.to_le_bytes().to_vec())],
            },
            Command::Spawn {
                token: None,
                components: vec![],
            },
        ]
    );
}

#[test]
fn a_truncated_kind_3_is_an_error() {
    let blob = u32s(&[0, 1, 3]);
    let mut m = GameModule::load(&guest(&blob, false)).unwrap();
    assert!(m.run_system(0, 0.0, &empty_rows()).is_err());
}

#[test]
fn the_spawned_callback_is_optional() {
    let blob = u32s(&[0, 0]);
    let mut m = GameModule::load(&guest(&blob, false)).unwrap();
    assert!(!m.has_spawned_callback());
    // Utan export är ett anrop en no-op, inte ett fel.
    m.notify_spawned(1, 2).unwrap();
}

#[test]
fn the_spawned_callback_receives_token_and_entity() {
    // rows 0, två kommandon: despawn E och despawn T (fylls i av ymer_spawned)
    let blob = u32s(&[0, 2, 1, 0, 1, 0]);
    let mut m = GameModule::load(&guest(&blob, true)).unwrap();
    assert!(m.has_spawned_callback());
    m.notify_spawned(7, 42).unwrap();
    let out = m.run_system(0, 0.0, &empty_rows()).unwrap();
    assert_eq!(
        out.commands,
        vec![
            Command::Despawn { entity: 42 },
            Command::Despawn { entity: 7 }
        ]
    );
}

#[test]
fn a_spawned_export_with_the_wrong_signature_is_refused_at_load() {
    let bad = String::from_utf8(guest(&u32s(&[0, 0]), false))
        .unwrap()
        .replace(
            "{export})",
            "",
        )
        .replace(
            "(i64.const 2048) (i64.const 32)) (i64.const 8)))",
            "(i64.const 2048) (i64.const 32)) (i64.const 8)))\n  (func (export \"ymer_spawned\") (param i32))",
        );
    let err = GameModule::load(bad.as_bytes()).err().expect("refused");
    assert!(format!("{err:#}").contains("ymer_spawned"), "{err:#}");
}
