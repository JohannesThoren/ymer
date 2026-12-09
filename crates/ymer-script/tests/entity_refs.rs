//! E-9: fälttypen `entity` och motorkomponenten `Parent`.

use ymer_script::{
    Description, ENGINE_COMPONENT_FLAG, FieldType, engine_component_index, engine_components,
};

#[test]
fn entity_is_a_four_byte_field_type() {
    let ty = FieldType::parse("entity").unwrap();
    assert_eq!(ty, FieldType::Entity);
    assert_eq!(ty.size_bytes(), 4);
    assert_eq!(ty.to_string(), "entity");
    assert!(FieldType::parse("entityx2").is_err());
}

#[test]
fn parent_is_engine_component_2() {
    let table = engine_components();
    assert_eq!(engine_component_index("Transform"), Some(0));
    assert_eq!(engine_component_index("Sprite"), Some(1));
    assert_eq!(engine_component_index("Parent"), Some(2));
    // Index 3 is Camera (E-3); new engine components are added after it.
    assert_eq!(engine_component_index("Camera"), Some(3));
    assert_eq!(table[3].name, "Camera");
    let parent = &table[2];
    assert_eq!(parent.fields.len(), 1);
    assert_eq!(parent.fields[0].name, "entity");
    assert_eq!(parent.fields[0].ty, FieldType::Entity);
    assert_eq!(parent.size_bytes(), 4);
}

#[test]
fn a_module_component_may_hold_entity_fields_and_name_parent() {
    let d = Description::from_json(
        br#"{"components":[{"name":"Link","fields":[{"name":"target","type":"entity"},{"name":"n","type":"u32"}]}],
             "systems":[{"id":0,"name":"s","reads":["Link","Parent"],"writes":["Parent"]}]}"#,
    )
    .unwrap();
    assert_eq!(d.components[0].size_bytes(), 8);
    assert_eq!(
        d.system_columns(&d.systems[0]).unwrap(),
        vec![0, (ENGINE_COMPONENT_FLAG | 2) as usize]
    );
    assert_eq!(d.row_size(&d.systems[0]).unwrap(), 4 + 8 + 4);
}

#[test]
fn parent_is_a_reserved_name() {
    let err =
        Description::from_json(br#"{"components":[{"name":"Parent","fields":[]}],"systems":[]}"#)
            .unwrap_err();
    assert!(format!("{err:#}").contains("Parent"));
}
