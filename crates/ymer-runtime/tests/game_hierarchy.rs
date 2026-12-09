//! E-9: motorkomponenten `Parent`, spawn med förälder, despawn som tar barnen och
//! fälttypen `entity` (ommappad av `load_scene`).

#[path = "support/recorder.rs"]
mod support;

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use support::{Recorded, Script, runtime, u32s};
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{DynamicComponent, DynamicValue};

/// A (1.0) <- B (2.0, länk till C) <- D (4.0); C (3.0) är en egen rot.
const SCENE: &str = r#"(entities: [
  (id: 0, components: {}, dynamic: {"Hp": {"v": 1.0}}),
  (id: 1, parent: Some(0), components: {}, dynamic: {"Hp": {"v": 2.0}, "Link": {"target": 2}}),
  (id: 2, components: {}, dynamic: {"Hp": {"v": 3.0}}),
  (id: 3, parent: Some(1), components: {}, dynamic: {"Hp": {"v": 4.0}}),
])"#;

const DESC: &str = r#"{"components":[
 {"name":"Hp","fields":[{"name":"v","type":"f32"}]},
 {"name":"Link","fields":[{"name":"target","type":"entity"}]}],
 "systems":[
  {"id":0,"name":"hp","reads":["Hp"],"writes":[]},
  {"id":1,"name":"parents","reads":["Hp","Parent"],"writes":["Parent"]},
  {"id":2,"name":"links","reads":["Link"],"writes":["Link"]},
  {"id":3,"name":"roots","queries":[{"name":"roots","reads":["Hp"],"without":["Parent"]}]}]}"#;

/// Rader med två ord: `(id, ord)`.
fn pairs(blob: &[u8]) -> Vec<(u32, u32)> {
    let w = u32s(blob);
    assert_eq!(w.len(), 1 + 2 * w[0] as usize, "{w:?}");
    (0..w[0] as usize)
        .map(|r| (w[1 + 2 * r], w[2 + 2 * r]))
        .collect()
}

/// Hp-värde -> entitets-id, från system 0.
fn ids(rec: &Recorded) -> HashMap<u32, u32> {
    pairs(&rec.input(0))
        .into_iter()
        .map(|(id, v)| (f32::from_bits(v) as u32, id))
        .collect()
}

/// En rad i system 1: `(id, Hp-värde, förälderns id)`.
type ParentRow = (u32, u32, u32);

/// Raderna i system 1.
fn parent_rows(rec: &Recorded) -> Vec<ParentRow> {
    let w = u32s(&rec.input(1));
    (0..w[0] as usize)
        .map(|r| {
            (
                w[1 + 3 * r],
                f32::from_bits(w[2 + 3 * r]) as u32,
                w[3 + 3 * r],
            )
        })
        .collect()
}

/// Entiteten med Hp-värdet `v`.
fn by_hp(rt: &mut GameRuntime, v: f32) -> Option<Entity> {
    rt.world_mut()
        .query::<(Entity, &DynamicComponent)>()
        .iter(rt.world())
        .find(|(_, dc)| dc.get("Hp").and_then(|f| f.get("v")) == Some(&DynamicValue::F32(v)))
        .map(|(e, _)| e)
}

fn parent_hp(rt: &mut GameRuntime, v: f32) -> Option<f32> {
    let e = by_hp(rt, v)?;
    let parent = rt.world().get::<ChildOf>(e)?.0;
    match rt
        .world()
        .get::<DynamicComponent>(parent)?
        .get("Hp")?
        .get("v")?
    {
        DynamicValue::F32(x) => Some(*x),
        _ => None,
    }
}

fn link_target_hp(rt: &mut GameRuntime, v: f32) -> Option<f32> {
    let e = by_hp(rt, v)?;
    let DynamicValue::Entity(Some(t)) = rt
        .world()
        .get::<DynamicComponent>(e)?
        .get("Link")?
        .get("target")?
        .clone()
    else {
        return None;
    };
    match rt.world().get::<DynamicComponent>(t)?.get("Hp")?.get("v")? {
        DynamicValue::F32(x) => Some(*x),
        _ => None,
    }
}

/// Id:n och system 1:s radordning från en körning utan skript (tilldelningen är deterministisk).
fn learn() -> (HashMap<u32, u32>, Vec<ParentRow>) {
    let (mut rt, rec) = runtime(DESC, &[], SCENE);
    rt.step(0.0).unwrap();
    (ids(&rec), parent_rows(&rec))
}

/// Byteoffset för förälderns id på raden för entiteten med Hp `v` i system 1.
fn parent_offset(rows: &[ParentRow], v: u32) -> u32 {
    let row = rows.iter().position(|r| r.1 == v).unwrap();
    4 + row as u32 * 12 + 8
}

#[test]
fn the_parent_column_carries_the_parents_id() {
    let (ids, rows) = learn();
    let mut rows = rows;
    rows.sort_by_key(|r| r.1);
    assert_eq!(rows, vec![(ids[&2], 2, ids[&1]), (ids[&4], 4, ids[&2])]);
}

#[test]
fn without_parent_selects_the_roots() {
    let (mut rt, rec) = runtime(DESC, &[], SCENE);
    rt.step(0.0).unwrap();
    let mut hp: Vec<u32> = pairs(&rec.input(3))
        .iter()
        .map(|r| f32::from_bits(r.1) as u32)
        .collect();
    hp.sort();
    assert_eq!(hp, vec![1, 3]);
}

#[test]
fn writing_parent_moves_the_entity_and_zero_detaches_it() {
    let (ids, rows) = learn();
    let script = Script::default()
        .patch(parent_offset(&rows, 2), ids[&3])
        .patch(parent_offset(&rows, 4), 0);
    let (mut rt, _) = runtime(DESC, &[(1, script)], SCENE);
    rt.step(0.0).unwrap();
    assert_eq!(parent_hp(&mut rt, 2.0), Some(3.0));
    assert_eq!(parent_hp(&mut rt, 4.0), None);
    let c = by_hp(&mut rt, 3.0).unwrap();
    assert_eq!(rt.world().get::<Children>(c).map(|c| c.len()), Some(1));
}

#[test]
fn a_parent_cycle_is_an_error_and_changes_nothing() {
    let (ids, rows) = learn();
    // B under sitt eget barn D.
    let script = Script::default().patch(parent_offset(&rows, 2), ids[&4]);
    let (mut rt, _) = runtime(DESC, &[(1, script)], SCENE);
    let err = format!("{:#}", rt.step(0.0).unwrap_err());
    assert!(err.contains("parents") && err.contains("Parent"), "{err}");
    assert_eq!(parent_hp(&mut rt, 2.0), Some(1.0));
    assert_eq!(parent_hp(&mut rt, 4.0), Some(2.0));
    // Sig själv.
    let script = Script::default().patch(parent_offset(&rows, 2), ids[&2]);
    let (mut rt, _) = runtime(DESC, &[(1, script)], SCENE);
    assert!(rt.step(0.0).is_err());
    assert_eq!(parent_hp(&mut rt, 2.0), Some(1.0));
}

#[test]
fn an_unknown_parent_id_is_an_error() {
    let (_, rows) = learn();
    let script = Script::default().patch(parent_offset(&rows, 2), 999);
    let (mut rt, _) = runtime(DESC, &[(1, script)], SCENE);
    let err = format!("{:#}", rt.step(0.0).unwrap_err());
    assert!(err.contains("999"), "{err}");
}

#[test]
fn spawn_with_a_parent() {
    let (ids, _) = learn();
    // spawn: Hp = 9.0, Parent (0x8000_0002) = C
    let script = Script::default().commands(&[1, 2, 2, 0, 9.0f32.to_bits(), 0x8000_0002, ids[&3]]);
    let (mut rt, _) = runtime(DESC, &[(0, script)], SCENE);
    rt.step(0.0).unwrap();
    assert_eq!(parent_hp(&mut rt, 9.0), Some(3.0));
}

#[test]
fn despawning_a_parent_takes_its_children() {
    let (ids, _) = learn();
    let script = Script::default().commands(&[1, 1, ids[&1]]);
    let (mut rt, rec) = runtime(DESC, &[(0, script)], SCENE);
    rt.step(0.0).unwrap();
    for v in [1.0, 2.0, 4.0] {
        assert!(by_hp(&mut rt, v).is_none(), "{v} borde vara borta");
    }
    assert!(by_hp(&mut rt, 3.0).is_some());
    // Systemet efter såg inga barn kvar.
    assert!(parent_rows(&rec).is_empty());
}

/// Byteoffset för Link.target på rad 0 i system 2 (en rad: B).
const LINK: u32 = 4 + 4;

#[test]
fn an_entity_field_carries_ids_both_ways() {
    let (ids, _) = learn();
    let (mut rt, rec) = runtime(DESC, &[], SCENE);
    rt.step(0.0).unwrap();
    assert_eq!(pairs(&rec.input(2)), vec![(ids[&2], ids[&3])]);

    let script = Script::default().patch(LINK, ids[&1]);
    let (mut rt, _) = runtime(DESC, &[(2, script)], SCENE);
    rt.step(0.0).unwrap();
    assert_eq!(link_target_hp(&mut rt, 2.0), Some(1.0));
}

#[test]
fn an_unknown_id_in_an_entity_field_is_an_error_naming_the_field() {
    let script = Script::default().patch(LINK, 999);
    let (mut rt, _) = runtime(DESC, &[(2, script)], SCENE);
    let err = format!("{:#}", rt.step(0.0).unwrap_err());
    assert!(err.contains("999") && err.contains("target"), "{err}");
    assert_eq!(link_target_hp(&mut rt, 2.0), Some(3.0));
}

#[test]
fn a_link_to_a_despawned_entity_reads_as_zero_and_is_cleared() {
    let (ids, _) = learn();
    let script = Script::default().commands(&[1, 1, ids[&3]]);
    let (mut rt, rec) = runtime(DESC, &[(0, script)], SCENE);
    rt.step(0.0).unwrap();
    assert_eq!(pairs(&rec.input(2)), vec![(ids[&2], 0)]);
    let b = by_hp(&mut rt, 2.0).unwrap();
    assert_eq!(
        rt.world()
            .get::<DynamicComponent>(b)
            .unwrap()
            .get("Link")
            .unwrap()
            .get("target"),
        Some(&DynamicValue::Entity(None))
    );
}

#[test]
fn load_scene_remaps_entity_fields_and_parents() {
    let (mut rt, rec) = runtime(DESC, &[], SCENE);
    let saved = rt.save_scene().to_ron().unwrap();
    rt.load_scene(ymer_scene::Scene::from_ron(&saved).unwrap())
        .unwrap();
    rt.step(0.0).unwrap();
    let ids = ids(&rec);
    assert_eq!(ids.len(), 4);
    assert_eq!(pairs(&rec.input(2)), vec![(ids[&2], ids[&3])], "{saved}");
    let mut rows = parent_rows(&rec);
    rows.sort_by_key(|r| r.1);
    assert_eq!(rows, vec![(ids[&2], 2, ids[&1]), (ids[&4], 4, ids[&2])]);
}
