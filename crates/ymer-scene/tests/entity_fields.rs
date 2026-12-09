//! E-9: fälttypen `entity` i dynamiska komponenter. I världen är värdet en `Entity`; i en
//! scenfil är det scenens id, och det ommappas när scenen sparas och laddas.

use bevy_ecs::prelude::*;
use ymer_scene::{
    DynamicComponent, DynamicValue, FieldType, Scene, TypeRegistry, register_builtin_types,
};

fn registry() -> TypeRegistry {
    let mut reg = TypeRegistry::new();
    register_builtin_types(&mut reg);
    reg.register_dynamic_json(&serde_json::json!({
        "name": "Link",
        "fields": [{"name": "target", "type": "entity"}, {"name": "n", "type": "u32"}],
    }))
    .unwrap();
    reg
}

fn target(world: &World, e: Entity) -> Option<Entity> {
    match world
        .get::<DynamicComponent>(e)?
        .get("Link")?
        .get("target")?
    {
        DynamicValue::Entity(t) => *t,
        other => panic!("not an entity value: {other:?}"),
    }
}

fn n_of(world: &World, e: Entity) -> u32 {
    match world
        .get::<DynamicComponent>(e)
        .unwrap()
        .get("Link")
        .unwrap()
        .get("n")
    {
        Some(DynamicValue::U32(n)) => *n,
        other => panic!("{other:?}"),
    }
}

#[test]
fn entity_is_a_field_type() {
    assert_eq!(FieldType::parse("entity").unwrap(), FieldType::Entity);
    assert_eq!(FieldType::Entity.name(), "entity");
}

#[test]
fn an_entity_default_must_be_empty() {
    let mut reg = TypeRegistry::new();
    let ok = reg.register_dynamic_json(&serde_json::json!({
        "name": "A", "fields": [{"name": "t", "type": "entity"}], "default": {"t": null},
    }));
    assert!(ok.is_ok());
    let err = reg
        .register_dynamic_json(&serde_json::json!({
            "name": "B", "fields": [{"name": "t", "type": "entity"}], "default": {"t": 3},
        }))
        .err()
        .expect("a default cannot point at an entity");
    assert!(format!("{err:#}").contains("'t'"), "{err:#}");
}

const SCENE: &str = r#"(entities: [
  (id: 5, components: {}, dynamic: {"Link": {"target": 9, "n": 1}}),
  (id: 9, components: {}, dynamic: {"Link": {"target": None, "n": 2}}),
])"#;

#[test]
fn a_scene_id_is_remapped_to_the_spawned_entity() {
    let reg = registry();
    let mut world = World::new();
    let map = Scene::from_ron(SCENE)
        .unwrap()
        .spawn_into(&mut world, &reg)
        .unwrap();
    assert_eq!(target(&world, map[&5]), Some(map[&9]));
    assert_eq!(target(&world, map[&9]), None);
}

#[test]
fn saving_writes_scene_ids_and_loading_restores_the_links() {
    let reg = registry();
    let mut world = World::new();
    Scene::from_ron(SCENE)
        .unwrap()
        .spawn_into(&mut world, &reg)
        .unwrap();
    let text = Scene::from_world(&mut world, &reg).to_ron().unwrap();

    let mut fresh = World::new();
    let map = Scene::from_ron(&text)
        .unwrap()
        .spawn_into(&mut fresh, &reg)
        .unwrap();
    let by_n = |n: u32| *map.values().find(|e| n_of(&fresh, **e) == n).unwrap();
    assert_eq!(target(&fresh, by_n(1)), Some(by_n(2)), "{text}");
    assert_eq!(target(&fresh, by_n(2)), None, "{text}");
}

#[test]
fn a_link_to_an_entity_outside_the_saved_set_becomes_empty() {
    let reg = registry();
    let mut world = World::new();
    let outside = world.spawn_empty().id();
    let root = world.spawn_empty().id();
    reg.get("Link")
        .unwrap()
        .write_json(
            &mut world,
            root,
            serde_json::json!({"target": outside.to_bits(), "n": 7}),
        )
        .unwrap();
    assert_eq!(target(&world, root), Some(outside));
    let prefab = Scene::from_subtree(&mut world, &reg, root);
    let mut fresh = World::new();
    let map = prefab.spawn_into(&mut fresh, &reg).unwrap();
    assert_eq!(target(&fresh, map[&0]), None);
}

#[test]
fn a_scene_link_to_a_missing_id_is_an_error_naming_the_field() {
    let text = r#"(entities: [(id: 0, components: {}, dynamic: {"Link": {"target": 42}})])"#;
    let mut world = World::new();
    let err = Scene::from_ron(text)
        .unwrap()
        .spawn_into(&mut world, &registry())
        .unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("target") && msg.contains("42"), "{msg}");
}

#[test]
fn read_and_write_in_the_same_world_keep_the_entity() {
    // Editorns ångra/gör om läser och skriver RON i samma värld.
    let reg = registry();
    let mut world = World::new();
    let map = Scene::from_ron(SCENE)
        .unwrap()
        .spawn_into(&mut world, &reg)
        .unwrap();
    let link = reg.get("Link").unwrap();
    let raw = link.read(&world, map[&5]).unwrap();
    let copy = world.spawn_empty().id();
    link.write(&mut world, copy, &raw).unwrap();
    assert_eq!(target(&world, copy), Some(map[&9]));
}
