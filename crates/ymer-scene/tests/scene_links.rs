//! Parent links in scenes: dangling or duplicate ids are errors, never panics, and saving
//! never writes a link to an entity that was left out.

use bevy_ecs::prelude::*;
use ymer_core::Transform;
use ymer_scene::{Scene, TypeRegistry, register_builtin_types};

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    register_builtin_types(&mut registry);
    registry
}

const T: &str =
    "(translation: (1.0, 2.0, 3.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";

#[test]
fn a_dangling_parent_id_is_an_error_naming_the_id() {
    let text = format!(
        r#"(entities: [(id: 0, parent: Some(99), components: {{"Transform": {T}}}, dynamic: {{}})])"#
    );
    let scene = Scene::from_ron(&text).unwrap();
    let mut world = World::new();
    let before = world.iter_entities().count();
    let err = scene.spawn_into(&mut world, &registry()).unwrap_err();
    assert!(err.to_string().contains("99"), "{err:#}");
    assert_eq!(
        world.iter_entities().count(),
        before,
        "nothing is spawned for a refused scene"
    );
}

#[test]
fn duplicate_ids_are_an_error_naming_the_id() {
    let text = format!(
        r#"(entities: [(id: 4, components: {{"Transform": {T}}}, dynamic: {{}}), (id: 4, components: {{"Transform": {T}}}, dynamic: {{}})])"#
    );
    let scene = Scene::from_ron(&text).unwrap();
    let mut world = World::new();
    let before = world.iter_entities().count();
    let err = scene.spawn_into(&mut world, &registry()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("duplicate") && msg.contains('4'), "{msg}");
    assert_eq!(world.iter_entities().count(), before);
}

#[test]
fn saving_a_child_of_an_unregistered_parent_links_to_the_nearest_saved_ancestor() {
    let reg = registry();
    let mut world = World::new();
    let grand = world.spawn(Transform::default()).id();
    let skipped = world.spawn_empty().id(); // no component the registry knows
    world.entity_mut(skipped).insert(ChildOf(grand));
    let child = world.spawn(Transform::default()).id();
    world.entity_mut(child).insert(ChildOf(skipped));

    let scene = Scene::from_world(&mut world, &reg);
    assert_eq!(scene.entities.len(), 2);
    // Every parent id refers to an entity in the scene, and it spawns again.
    let ids: Vec<u32> = scene.entities.iter().map(|e| e.id).collect();
    for e in &scene.entities {
        if let Some(p) = e.parent {
            assert!(ids.contains(&p), "parent {p} not in {ids:?}");
        }
    }
    assert_eq!(
        scene.entities.iter().filter(|e| e.parent.is_some()).count(),
        1
    );
    let mut world2 = World::new();
    scene.spawn_into(&mut world2, &reg).unwrap();
}
