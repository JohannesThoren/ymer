//! Gästsidan av E-9: fälttypen `entity` och motorkomponenten `Parent`.

use ymer_core::guest::{ENGINE_COMPONENTS, ENGINE_FLAG, FieldType, ModuleBuilder, Value};

fn le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

#[test]
fn entity_is_a_four_byte_type_named_entity() {
    assert_eq!(FieldType::Entity.size(), 4);
    assert_eq!(FieldType::Entity.name(), "entity");
}

#[test]
fn parent_is_engine_component_2() {
    assert_eq!(ENGINE_COMPONENTS[2].0, "Parent");
    assert_eq!(ENGINE_COMPONENTS[2].1, &[("entity", FieldType::Entity)]);
}

#[test]
fn entity_fields_read_write_and_spawn() {
    let mut m = ModuleBuilder::new();
    m.component("Link", &[("target", FieldType::Entity)], "{}");
    m.system(0, "s", &["Link", "Parent"], &["Link"], |_, rows| {
        let target = rows.field("Link", "target");
        let parent = rows.field("Parent", "entity");
        assert_eq!(rows.get_entity(0, target), 5);
        assert_eq!(rows.get_entity(0, parent), 9);
        rows.set_entity(0, target, 0);
        rows.spawn(&[
            ("Link", &[("target", Value::Entity(9))]),
            ("Parent", &[("entity", Value::Entity(5))]),
        ])
        .unwrap();
    });
    assert!(
        m.description_json()
            .contains(r#"{"name":"target","type":"entity"}"#)
    );
    let input = [le(1), le(3), le(5), le(9)].concat();
    let out = m.run_system(0, 0.0, &input).unwrap();
    let want = [
        le(1),
        le(3),
        le(0),
        le(9),
        le(1),
        le(2),
        le(2),
        le(0),
        le(9),
        le(ENGINE_FLAG | 2),
        le(5),
    ]
    .concat();
    assert_eq!(out, want);
}

#[test]
#[should_panic(expected = "entity")]
fn an_entity_field_is_not_a_u32() {
    let mut m = ModuleBuilder::new();
    m.component("Link", &[("target", FieldType::Entity)], "{}");
    m.system(0, "s", &["Link"], &[], |_, rows| {
        let f = rows.field("Link", "target");
        rows.get_u32(0, f);
    });
    let _ = m.run_system(0, 0.0, &[le(1), le(3), le(5)].concat());
}
