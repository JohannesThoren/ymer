//! E-33: frågor går via bevys arketyper (markörer per modulkomponent) i stället för att
//! skanna världen. Samma rader och samma ordning som förut: entiteter i olika arketyper
//! kommer i `Entity`-ordning, och en komponent som läggs till eller tas bort mellan två
//! bildrutor syns i nästa.

#[path = "support/recorder.rs"]
mod support;

use bevy_ecs::prelude::*;
use serde_json::json;
use support::{runtime, u32s};
use ymer_scene::{DynamicComponent, DynamicFields, DynamicValue, sync_module_markers};

const T: &str =
    "(translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";

/// Sex entiteter med `Hp` (värdet är scenens id) i fyra olika arketyper, omväxlande.
fn scene() -> String {
    let mut out = String::from("(entities: [\n");
    for i in 0..6u32 {
        let components = if i % 2 == 0 {
            format!("{{\"Transform\": {T}}}")
        } else {
            "{}".to_string()
        };
        let extra = if i % 3 == 0 { r#", "Tag": {}"# } else { "" };
        out.push_str(&format!(
            "  (id: {i}, components: {components}, dynamic: {{\"Hp\": {{\"v\": {i}.0}}{extra}}}),\n"
        ));
    }
    out.push_str("])");
    out
}

fn desc(queries: &str) -> String {
    format!(
        r#"{{"components":[
 {{"name":"Hp","fields":[{{"name":"v","type":"f32"}}]}},
 {{"name":"Tag","fields":[]}}],
 "systems":[{{"id":0,"name":"s","queries":[{queries}]}}]}}"#
    )
}

/// `(id, Hp.v)` per rad i en blob med en sektion där varje rad är `u32 id, f32 v`.
fn rows(blob: &[u8]) -> Vec<(u32, f32)> {
    let w = u32s(blob);
    let n = w[0] as usize;
    assert_eq!(w.len(), 1 + 2 * n, "{w:?}");
    (0..n)
        .map(|r| (w[1 + 2 * r], f32::from_bits(w[2 + 2 * r])))
        .collect()
}

/// `Hp.v` för de entiteter som `keep` släpper igenom, i `Entity`-ordning: det som en fråga ger.
fn in_entity_order(world: &mut World, keep: impl Fn(&DynamicComponent, bool) -> bool) -> Vec<f32> {
    let mut q = world.query::<(Entity, &DynamicComponent, Has<ymer_core::Transform>)>();
    let mut v: Vec<(Entity, f32)> = q
        .iter(world)
        .filter(|(_, dc, t)| keep(dc, *t))
        .filter_map(|(e, dc, _)| match dc.get("Hp")?.get("v")? {
            DynamicValue::F32(v) => Some((e, *v)),
            _ => None,
        })
        .collect();
    v.sort_by_key(|p| p.0);
    v.into_iter().map(|p| p.1).collect()
}

fn tagged(dc: &DynamicComponent, _: bool) -> bool {
    dc.get("Tag").is_some()
}

fn values(blob: &[u8]) -> Vec<f32> {
    rows(blob).iter().map(|r| r.1).collect()
}

fn entity_with_hp(world: &mut World, v: f32) -> Entity {
    let mut q = world.query::<(Entity, &DynamicComponent)>();
    q.iter(world)
        .find(|(_, dc)| dc.get("Hp").and_then(|f| f.get("v")) == Some(&DynamicValue::F32(v)))
        .map(|(e, _)| e)
        .expect("entity with that Hp")
}

#[test]
fn rows_from_several_archetypes_come_in_entity_order() {
    let (mut rt, rec) = runtime(&desc(r#"{"name":"q","reads":["Hp"]}"#), &[], &scene());
    rt.step(0.0).unwrap();
    let got = rows(&rec.input(0));
    let want = in_entity_order(rt.world_mut(), |_, _| true);
    assert_eq!(got.iter().map(|r| r.1).collect::<Vec<_>>(), want);
    assert_eq!(want.len(), 6);
    let ids: Vec<u32> = got.iter().map(|r| r.0).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
}

#[test]
fn with_and_without_a_marker_component_pick_archetypes() {
    let (mut rt, rec) = runtime(
        &desc(r#"{"name":"q","reads":["Hp"],"with":["Tag","Transform"]}"#),
        &[],
        &scene(),
    );
    rt.step(0.0).unwrap();
    // Tag på 0 och 3, Transform på 0, 2, 4.
    assert_eq!(values(&rec.input(0)), vec![0.0]);

    let (mut rt, rec) = runtime(
        &desc(r#"{"name":"q","reads":["Hp"],"without":["Tag"]}"#),
        &[],
        &scene(),
    );
    rt.step(0.0).unwrap();
    let want = in_entity_order(rt.world_mut(), |dc, _| !tagged(dc, false));
    assert_eq!(values(&rec.input(0)), want);
    assert_eq!(want.len(), 4);
}

#[test]
fn a_component_added_or_removed_between_frames_is_seen_in_the_next() {
    let (mut rt, rec) = runtime(
        &desc(r#"{"name":"q","reads":["Hp"],"with":["Tag"]}"#),
        &[],
        &scene(),
    );
    rt.step(0.0).unwrap();
    let check = |rt: &mut ymer_runtime::game_runtime::GameRuntime, n: usize| {
        let want = in_entity_order(rt.world_mut(), tagged);
        assert_eq!(values(&rec.input(0)), want);
        assert_eq!(want.len(), n);
    };
    check(&mut rt, 2);

    // Som editorns "Add Component" och "Remove Component": via registret.
    let tag = *rt.registry().get("Tag").unwrap();
    let e1 = entity_with_hp(rt.world_mut(), 1.0);
    tag.write_json(rt.world_mut(), e1, json!({})).unwrap();
    let e3 = entity_with_hp(rt.world_mut(), 3.0);
    tag.remove(rt.world_mut(), e3);
    rt.step(0.0).unwrap();
    check(&mut rt, 2);
    assert!(values(&rec.input(0)).contains(&1.0));

    // På plats via `get_mut`, med synk efteråt.
    let e5 = entity_with_hp(rt.world_mut(), 5.0);
    rt.world_mut()
        .get_mut::<DynamicComponent>(e5)
        .unwrap()
        .insert("Tag", DynamicFields::default());
    sync_module_markers(rt.world_mut(), e5);
    rt.step(0.0).unwrap();
    check(&mut rt, 3);

    // Hela komponenten bort: entiteten lämnar frågan.
    rt.world_mut().entity_mut(e1).remove::<DynamicComponent>();
    rt.step(0.0).unwrap();
    check(&mut rt, 2);
    assert!(!values(&rec.input(0)).contains(&1.0));
}
