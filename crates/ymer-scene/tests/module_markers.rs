//! E-33: every module component on an entity has a marker component in bevy, so a query can
//! pick archetypes instead of looking into each entity's `DynamicComponent`. The marker must
//! follow the component through every way it comes and goes.

use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryBuilder;
use serde_json::json;
use ymer_scene::{
    DynamicComponent, DynamicFields, DynamicSchema, Scene, TypeRegistry, module_marker,
    register_builtin_types,
};

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    register_builtin_types(&mut registry);
    for name in ["Hp", "Tag"] {
        let schema = DynamicSchema::from_json(&json!([{ "name": "v", "type": "f32" }])).unwrap();
        registry
            .register_dynamic(name, schema, json!({ "v": 1.0 }))
            .unwrap();
    }
    registry
}

/// The entities that the marker for `name` puts in a query, sorted.
fn marked(world: &mut World, name: &str) -> Vec<Entity> {
    let id = module_marker(world, name);
    let mut q = QueryBuilder::<Entity>::new(world).with_id(id).build();
    let mut v: Vec<Entity> = q.iter(world).collect();
    v.sort();
    v
}

/// The entities whose `DynamicComponent` holds `name`, sorted: what the markers must match.
fn holding(world: &mut World, name: &str) -> Vec<Entity> {
    let mut q = world.query::<(Entity, &DynamicComponent)>();
    let mut v: Vec<Entity> = q
        .iter(world)
        .filter(|(_, dc)| dc.get(name).is_some())
        .map(|(e, _)| e)
        .collect();
    v.sort();
    v
}

fn agree(world: &mut World) {
    for name in ["Hp", "Tag"] {
        assert_eq!(marked(world, name), holding(world, name), "marker {name}");
    }
}

#[test]
fn markers_follow_the_registry_paths() {
    let reg = registry();
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    reg.get("Hp").unwrap().insert_default(&mut world, a);
    reg.get("Hp").unwrap().insert_default(&mut world, b);
    // In place: `b` already has a DynamicComponent.
    reg.get("Tag")
        .unwrap()
        .write_json(&mut world, b, json!({ "v": 2.0 }))
        .unwrap();
    agree(&mut world);
    assert_eq!(marked(&mut world, "Tag"), vec![b]);

    // Removing one of two keeps the other; removing the last takes the component away.
    reg.get("Hp").unwrap().remove(&mut world, b);
    agree(&mut world);
    reg.get("Hp").unwrap().remove(&mut world, a);
    agree(&mut world);
    assert!(marked(&mut world, "Hp").is_empty());
    assert_eq!(marked(&mut world, "Tag"), vec![b]);
}

#[test]
fn markers_follow_scene_spawns() {
    let reg = registry();
    let mut world = World::new();
    let scene = Scene::from_ron(
        r#"(entities: [
  (id: 0, components: {}, dynamic: {"Hp": {"v": 1.0}}),
  (id: 1, components: {}, dynamic: {"Hp": {"v": 1.0}, "Tag": {"v": 1.0}}),
  (id: 2, components: {}, dynamic: {"Tag": {"v": 1.0}}),
])"#,
    )
    .unwrap();
    scene.spawn_into(&mut world, &reg).unwrap();
    agree(&mut world);
    assert_eq!(marked(&mut world, "Hp").len(), 2);
}

#[test]
fn markers_follow_a_component_inserted_replaced_and_removed_whole() {
    let mut world = World::new();
    let mut fields = DynamicComponent::default();
    fields.insert("Hp", DynamicFields::default());
    fields.insert("Tag", DynamicFields::default());
    let e = world.spawn(fields).id();
    agree(&mut world);
    assert_eq!(marked(&mut world, "Hp"), vec![e]);

    // Replaced by a component without `Hp`.
    let mut only_tag = DynamicComponent::default();
    only_tag.insert("Tag", DynamicFields::default());
    world.entity_mut(e).insert(only_tag);
    agree(&mut world);
    assert!(marked(&mut world, "Hp").is_empty());

    world.entity_mut(e).remove::<DynamicComponent>();
    agree(&mut world);
    assert!(marked(&mut world, "Tag").is_empty());

    // Despawn takes everything along and leaves nothing to sync.
    let mut again = DynamicComponent::default();
    again.insert("Hp", DynamicFields::default());
    let f = world.spawn(again).id();
    world.despawn(f);
    agree(&mut world);
}

#[test]
fn a_marker_is_registered_once_per_name_and_world() {
    let mut world = World::new();
    let a = module_marker(&mut world, "Hp");
    assert_eq!(module_marker(&mut world, "Hp"), a);
    assert_ne!(module_marker(&mut world, "Tag"), a);
}
