//! Gästsidan av E-8: spawn med token och `ymer_spawned`.

use ymer_core::guest::{self, FieldType, ModuleBuilder, Value};

fn le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

#[test]
fn spawn_with_token_writes_kind_3() {
    let mut m = ModuleBuilder::new();
    m.component("Hp", &[("v", FieldType::F32)], "{}");
    m.system(0, "s", &[], &[], |_, rows| {
        rows.spawn_with_token(42, &[("Hp", &[("v", Value::F32(2.0))])])
            .unwrap();
        assert!(rows.spawn_with_token(1, &[("Nope", &[])]).is_err());
    });
    let out = m.run_system(0, 0.0, &le(0)).unwrap();
    let want = [
        le(0),
        le(1),
        le(3),
        le(42),
        le(1),
        le(0),
        2.0f32.to_le_bytes(),
    ]
    .concat();
    assert_eq!(out, want);
}

#[test]
fn the_spawned_callback_fills_the_token_table() {
    assert_eq!(guest::spawned(7), None);
    guest::abi_spawned(7, 1234);
    guest::abi_spawned(8, 99);
    assert_eq!(guest::spawned(7), Some(1234));
    // `take_spawned` tar bort posten.
    assert_eq!(guest::take_spawned(7), Some(1234));
    assert_eq!(guest::spawned(7), None);
    assert_eq!(guest::spawned(8), Some(99));
    // En återanvänd token skriver över.
    guest::abi_spawned(8, 100);
    assert_eq!(guest::spawned(8), Some(100));
}
