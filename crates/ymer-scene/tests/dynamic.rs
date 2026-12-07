use bevy_ecs::prelude::*;
use serde_json::json;
use ymer_scene::{
    DynamicComponent, DynamicSchema, DynamicValue, FieldType, Scene, TypeRegistry,
    register_builtin_types,
};

fn health_schema() -> DynamicSchema {
    DynamicSchema::from_json(&json!([
        { "name": "hp", "type": "f32" },
        { "name": "max", "type": "f32" }
    ]))
    .unwrap()
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    register_builtin_types(&mut registry);
    registry
        .register_dynamic(
            "Health",
            health_schema(),
            json!({ "hp": 10.0, "max": 10.0 }),
        )
        .unwrap();
    registry
}

fn spawn_with(
    world: &mut World,
    registry: &TypeRegistry,
    name: &str,
    value: serde_json::Value,
) -> Entity {
    let entity = world.spawn_empty().id();
    registry
        .get(name)
        .unwrap()
        .write_json(world, entity, value)
        .unwrap();
    entity
}

#[test]
fn round_trips_through_ron_file() {
    let reg = registry();
    let mut world = World::new();
    spawn_with(
        &mut world,
        &reg,
        "Health",
        json!({ "hp": 3.5, "max": 12.0 }),
    );
    let scene = Scene::from_world(&mut world, &reg);

    let path = std::env::temp_dir().join("ymer_dynamic_roundtrip.ron");
    scene.save(&path).unwrap();
    let loaded = Scene::load(&path).unwrap();
    let _ = std::fs::remove_file(&path);

    let reg2 = registry();
    let mut world2 = World::new();
    let map = loaded.spawn_into(&mut world2, &reg2).unwrap();
    let entity = *map.values().next().unwrap();

    let comp = world2.get::<DynamicComponent>(entity).unwrap();
    let health = comp.get("Health").unwrap();
    assert_eq!(health.get("hp"), Some(&DynamicValue::F32(3.5)));
    assert_eq!(health.get("max"), Some(&DynamicValue::F32(12.0)));

    // Serialises to the same text again.
    let again = Scene::from_world(&mut world2, &reg2);
    assert_eq!(scene.to_ron().unwrap(), again.to_ron().unwrap());
}

#[test]
fn all_field_types_round_trip() {
    let schema = DynamicSchema::from_json(&json!([
        { "name": "a", "type": "f32" },
        { "name": "b", "type": "i32" },
        { "name": "c", "type": "u32" },
        { "name": "d", "type": "bool" },
        { "name": "e", "type": "f32x3" },
        { "name": "f", "type": "i32x2" },
        { "name": "g", "type": "u32x4" }
    ]))
    .unwrap();
    let default =
        json!({"a":0.5,"b":-4,"c":7,"d":true,"e":[1.0,2.5,-3.0],"f":[-1,2],"g":[1,2,3,4]});
    let mut reg = TypeRegistry::new();
    reg.register_dynamic("All", schema, default.clone())
        .unwrap();

    let mut world = World::new();
    let e = world.spawn_empty().id();
    reg.get("All").unwrap().insert_default(&mut world, e);
    let scene = Scene::from_world(&mut world, &reg);
    let text = scene.to_ron().unwrap();
    let mut world2 = World::new();
    let map = Scene::from_ron(&text)
        .unwrap()
        .spawn_into(&mut world2, &reg)
        .unwrap();
    let e2 = *map.values().next().unwrap();
    assert_eq!(
        reg.get("All").unwrap().read_json(&world2, e2).unwrap(),
        default
    );
}

#[test]
fn unknown_field_is_error() {
    let reg = registry();
    let mut world = World::new();
    let e = world.spawn_empty().id();
    let err = reg
        .get("Health")
        .unwrap()
        .write_json(&mut world, e, json!({ "hp": 1.0, "mana": 2.0 }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Health") && err.contains("mana"), "{err}");
    assert!(world.get::<DynamicComponent>(e).is_none());
}

#[test]
fn wrong_type_is_error() {
    let reg = registry();
    let mut world = World::new();
    let e = world.spawn_empty().id();
    let err = reg
        .get("Health")
        .unwrap()
        .write_json(&mut world, e, json!({ "hp": "lots" }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Health") && err.contains("hp"), "{err}");
}

#[test]
fn wrong_type_in_ron_file_is_error() {
    let reg = registry();
    let text = r#"(entities: [(id: 0, components: {}, dynamic: {"Health": {"hp": true}})])"#;
    let scene = Scene::from_ron(text).unwrap();
    let mut world = World::new();
    let err = scene.spawn_into(&mut world, &reg).unwrap_err().to_string();
    assert!(err.contains("Health") && err.contains("hp"), "{err}");
}

#[test]
fn out_of_range_and_bad_array_length_are_errors() {
    let mut reg = TypeRegistry::new();
    let schema = DynamicSchema::from_json(&json!([
        { "name": "n", "type": "u32" },
        { "name": "v", "type": "f32x3" }
    ]))
    .unwrap();
    reg.register_dynamic("P", schema, json!({ "n": 0, "v": [0.0, 0.0, 0.0] }))
        .unwrap();
    let mut world = World::new();
    let e = world.spawn_empty().id();
    let t = reg.get("P").unwrap();
    let err = t
        .write_json(&mut world, e, json!({ "n": -1 }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("P") && err.contains('n'), "{err}");
    let err = t
        .write_json(&mut world, e, json!({ "v": [1.0, 2.0] }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("P") && err.contains('v'), "{err}");
}

#[test]
fn missing_fields_come_from_default() {
    let reg = registry();
    let mut world = World::new();
    let e = spawn_with(&mut world, &reg, "Health", json!({ "hp": 2.0 }));
    let h = world
        .get::<DynamicComponent>(e)
        .unwrap()
        .get("Health")
        .unwrap();
    assert_eq!(h.get("hp"), Some(&DynamicValue::F32(2.0)));
    assert_eq!(h.get("max"), Some(&DynamicValue::F32(10.0)));

    // Also from a scene file.
    let text = r#"(entities: [(id: 0, components: {}, dynamic: {"Health": {}})])"#;
    let mut world2 = World::new();
    let map = Scene::from_ron(text)
        .unwrap()
        .spawn_into(&mut world2, &reg)
        .unwrap();
    let h = world2
        .get::<DynamicComponent>(map[&0])
        .unwrap()
        .get("Health")
        .unwrap();
    assert_eq!(h.get("hp"), Some(&DynamicValue::F32(10.0)));
}

#[test]
fn two_dynamic_components_on_one_entity() {
    let mut reg = registry();
    reg.register_dynamic(
        "Mana",
        DynamicSchema::from_json(&json!([{ "name": "mp", "type": "i32" }])).unwrap(),
        json!({ "mp": 5 }),
    )
    .unwrap();
    let mut world = World::new();
    let e = spawn_with(&mut world, &reg, "Health", json!({ "hp": 1.0 }));
    reg.get("Mana")
        .unwrap()
        .write_json(&mut world, e, json!({ "mp": 9 }))
        .unwrap();
    assert!(reg.get("Health").unwrap().read_json(&world, e).is_some());
    assert_eq!(
        reg.get("Mana").unwrap().read_json(&world, e).unwrap(),
        json!({ "mp": 9 })
    );

    let scene = Scene::from_world(&mut world, &reg);
    let mut world2 = World::new();
    let map = scene.spawn_into(&mut world2, &reg).unwrap();
    let e2 = *map.values().next().unwrap();
    assert_eq!(
        reg.get("Mana").unwrap().read_json(&world2, e2).unwrap(),
        json!({ "mp": 9 })
    );
    assert_eq!(
        reg.get("Health").unwrap().read_json(&world2, e2).unwrap(),
        json!({ "hp": 1.0, "max": 10.0 })
    );

    // Removing one leaves the other.
    reg.get("Mana").unwrap().remove(&mut world2, e2);
    assert!(reg.get("Mana").unwrap().read_json(&world2, e2).is_none());
    assert!(reg.get("Health").unwrap().read_json(&world2, e2).is_some());
}

#[test]
fn unregistered_dynamic_name_in_scene_is_error() {
    let reg = registry();
    let text = r#"(entities: [(id: 0, components: {}, dynamic: {"Ghost": {"x": 1.0}})])"#;
    let scene = Scene::from_ron(text).unwrap();
    let mut world = World::new();
    let err = scene.spawn_into(&mut world, &reg).unwrap_err().to_string();
    assert!(err.contains("Ghost"), "{err}");
}

/// Ymer 1-scener kan innehålla komponenten `Script`, som inte finns längre.
/// Den hoppas över med en varning; resten av entiteten laddas som vanligt.
#[test]
fn legacy_script_component_is_skipped_and_others_load() {
    let reg = registry();
    assert!(reg.get("Script").is_none());
    let text = r#"(entities: [(id: 0, components: {
        "Name": ("spinnare"),
        "Script": ("scripts/spin.ts"),
        "Transform": (translation: (1.0, 2.0, 3.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)),
    })])"#;
    let scene = Scene::from_ron(text).unwrap();
    let mut world = World::new();
    let map = scene.spawn_into(&mut world, &reg).unwrap();
    let entity = map[&0];
    assert_eq!(
        world.get::<ymer_core::EntityName>(entity).unwrap().0,
        "spinnare"
    );
    let transform = world.get::<ymer_core::Transform>(entity).unwrap();
    assert_eq!(transform.translation.to_array(), [1.0, 2.0, 3.0]);
}

#[test]
fn builtin_scenes_do_not_gain_a_dynamic_key() {
    let reg = registry();
    let mut world = World::new();
    world.spawn(ymer_core::EntityName("x".into()));
    let text = Scene::from_world(&mut world, &reg).to_ron().unwrap();
    assert!(!text.contains("dynamic"), "{text}");
}

#[test]
fn registration_validation() {
    let mut reg = registry();
    // a default of the wrong type is still refused
    assert!(
        reg.register_dynamic("Bad", health_schema(), json!({ "hp": "x" }))
            .is_err()
    );
    assert!(
        reg.register_dynamic("Bad", health_schema(), json!(5))
            .is_err()
    );
    // collides with built-in
    assert!(
        reg.register_dynamic(
            "Transform",
            health_schema(),
            json!({ "hp": 1.0, "max": 1.0 })
        )
        .is_err()
    );
    // type strings
    assert_eq!(FieldType::parse("f32x3").unwrap(), FieldType::F32s(3));
    assert!(FieldType::parse("f32x0").is_err());
    assert!(FieldType::parse("f32x17").is_err());
    assert!(FieldType::parse("string").is_err());
}

#[test]
fn registers_from_description_json() {
    let mut reg = TypeRegistry::new();
    let comp = json!({ "name": "Health",
        "fields": [ { "name": "hp", "type": "f32" }, { "name": "max", "type": "f32" } ],
        "default": { "hp": 10.0, "max": 10.0 } });
    reg.register_dynamic_json(&comp).unwrap();
    assert!(reg.get("Health").unwrap().is_dynamic());
}

#[test]
fn a_missing_null_or_partial_default_is_filled_with_zeros() {
    let schema = || {
        DynamicSchema::from_json(&json!([
            { "name": "hp", "type": "f32" },
            { "name": "n", "type": "u32" },
            { "name": "on", "type": "bool" },
            { "name": "v", "type": "f32x3" },
            { "name": "i", "type": "i32x2" }
        ]))
        .unwrap()
    };
    let zeros = json!({ "hp": 0.0, "n": 0, "on": false, "v": [0.0, 0.0, 0.0], "i": [0, 0] });
    let mut reg = TypeRegistry::new();
    reg.register_dynamic("Null", schema(), json!(null)).unwrap();
    reg.register_dynamic("Empty", schema(), json!({})).unwrap();
    reg.register_dynamic("Partial", schema(), json!({ "hp": 2.5 }))
        .unwrap();
    // `default` left out of the description entirely.
    reg.register_dynamic_json(
        &json!({ "name": "Absent", "fields": [{ "name": "hp", "type": "f32" }] }),
    )
    .unwrap();

    let mut world = World::new();
    for (name, expected) in [
        ("Null", zeros.clone()),
        ("Empty", zeros.clone()),
        (
            "Partial",
            json!({ "hp": 2.5, "n": 0, "on": false, "v": [0.0, 0.0, 0.0], "i": [0, 0] }),
        ),
        ("Absent", json!({ "hp": 0.0 })),
    ] {
        let e = world.spawn_empty().id();
        reg.get(name).unwrap().insert_default(&mut world, e);
        assert_eq!(
            reg.get(name).unwrap().read_json(&world, e).unwrap(),
            expected,
            "{name}"
        );
    }
}
