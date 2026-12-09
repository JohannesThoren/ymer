//! E-6: system med flera frågor mot en riktig värld (handskriven WAT-modul, se
//! `support/recorder.rs`).

#[path = "support/recorder.rs"]
mod support;

use bevy_ecs::prelude::*;
use support::{Script, runtime, u32s};
use ymer_core::Transform;
use ymer_scene::{DynamicComponent, DynamicValue};

const T: &str =
    "(translation: (%X%, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";

fn scene() -> String {
    let t = |x: f32| T.replace("%X%", &format!("{x:?}"));
    format!(
        r#"(entities: [
  (id: 0, components: {{"Transform": {a}}}, dynamic: {{"Hunter": {{"speed": 2.0}}}}),
  (id: 1, components: {{"Transform": {b}}}, dynamic: {{"Prey": {{"hp": 10.0}}}}),
  (id: 2, components: {{}}, dynamic: {{"Hunter": {{"speed": 3.0}}, "Prey": {{"hp": 20.0}}}}),
])"#,
        a = t(1.0),
        b = t(5.0),
    )
}

fn desc(queries: &str) -> String {
    format!(
        r#"{{"components":[
 {{"name":"Hunter","fields":[{{"name":"speed","type":"f32"}}]}},
 {{"name":"Prey","fields":[{{"name":"hp","type":"f32"}}]}}],
 "systems":[{{"id":0,"name":"chase","queries":[{queries}]}}]}}"#
    )
}

const TWO: &str = r#"{"name":"hunters","reads":["Hunter"],"writes":["Hunter"]},
                     {"name":"prey","reads":["Prey"],"writes":["Prey"]}"#;

/// Fältvärdet `component.field` (f32) för varje entitet med komponenten, sorterat.
fn values(world: &mut World, component: &str, field: &str) -> Vec<f32> {
    let mut q = world.query::<&DynamicComponent>();
    let mut out: Vec<f32> = q
        .iter(world)
        .filter_map(|dc| match dc.get(component)?.get(field)? {
            DynamicValue::F32(v) => Some(*v),
            _ => None,
        })
        .collect();
    out.sort_by(f32::total_cmp);
    out
}

/// Sektionerna i en input-blob där varje rad är `u32 id, f32 värde`: `(id, värde)` per rad.
fn sections(blob: &[u8], count: usize) -> Vec<Vec<(u32, f32)>> {
    let w = u32s(blob);
    let mut at = 0;
    let mut out = Vec::new();
    for _ in 0..count {
        let n = w[at] as usize;
        out.push(
            (0..n)
                .map(|r| (w[at + 1 + 2 * r], f32::from_bits(w[at + 2 + 2 * r])))
                .collect(),
        );
        at += 1 + 2 * n;
    }
    assert_eq!(at, w.len(), "hela blobben är sektioner");
    out
}

fn sorted(mut v: Vec<f32>) -> Vec<f32> {
    v.sort_by(f32::total_cmp);
    v
}

#[test]
fn each_query_gets_its_own_section_with_shared_entity_ids() {
    let (mut rt, rec) = runtime(&desc(TWO), &[], &scene());
    rt.step(0.0).unwrap();
    let s = sections(&rec.input(0), 2);
    let (hunters, prey) = (&s[0], &s[1]);
    assert_eq!(
        sorted(hunters.iter().map(|r| r.1).collect()),
        vec![2.0, 3.0]
    );
    assert_eq!(sorted(prey.iter().map(|r| r.1).collect()), vec![10.0, 20.0]);
    let id_of = |rows: &[(u32, f32)], v: f32| rows.iter().find(|r| r.1 == v).unwrap().0;
    // Entitet 2 (Hunter 3.0, Prey 20.0) har samma id i båda frågorna.
    assert_eq!(id_of(hunters, 3.0), id_of(prey, 20.0));
    let (a, b, c) = (id_of(hunters, 2.0), id_of(hunters, 3.0), id_of(prey, 10.0));
    assert!(a != 0 && b != 0 && c != 0, "0 är aldrig ett entitets-id");
    assert!(a != b && a != c && b != c);
}

#[test]
fn entity_ids_are_stable_between_frames() {
    let (mut rt, rec) = runtime(&desc(TWO), &[], &scene());
    rt.step(0.0).unwrap();
    let first = u32s(&rec.input(0));
    rt.step(0.0).unwrap();
    assert_eq!(u32s(&rec.input(0)), first);
}

#[test]
fn writes_apply_in_every_query() {
    let (mut rt, rec) = runtime(&desc(TWO), &[], &scene());
    rt.step(0.0).unwrap();
    let before = sections(&rec.input(0), 2);
    // hunters rad 0 speed vid 8; prey-sektionen börjar vid 4 + 2*8 = 20, rad 0 hp vid 28.
    let script = Script::default().patch_f32(8, 9.0).patch_f32(28, 7.0);
    let (mut rt, _) = runtime(&desc(TWO), &[(0, script)], &scene());
    rt.step(0.0).unwrap();
    let h_other = before[0][1].1;
    let p_other = before[1][1].1;
    assert_eq!(
        values(rt.world_mut(), "Hunter", "speed"),
        sorted(vec![9.0, h_other])
    );
    assert_eq!(
        values(rt.world_mut(), "Prey", "hp"),
        sorted(vec![7.0, p_other])
    );
}

#[test]
fn a_column_written_by_two_queries_for_the_same_entity_is_an_error_naming_the_system() {
    let queries = r#"{"name":"a","reads":["Hunter"],"writes":["Hunter"]},
                     {"name":"b","reads":["Prey"],"writes":["Hunter"]}"#;
    let script = Script::default().patch_f32(8, 99.0);
    let (mut rt, _) = runtime(&desc(queries), &[(0, script)], &scene());
    let err = format!("{:#}", rt.step(0.0).unwrap_err());
    assert!(
        err.contains("chase")
            && err.contains("Hunter")
            && err.contains("\"a\"")
            && err.contains("\"b\""),
        "{err}"
    );
    assert_eq!(values(rt.world_mut(), "Hunter", "speed"), vec![2.0, 3.0]);
}

#[test]
fn disjoint_queries_may_write_the_same_column() {
    // Transform skrivs av två frågor, men ingen entitet finns i båda.
    let queries = r#"{"name":"h","reads":["Hunter"],"writes":["Transform"]},
                     {"name":"p","reads":["Prey"],"writes":["Transform"]}"#;
    let scene = scene().replace(
        r#"(id: 2, components: {}, dynamic: {"Hunter": {"speed": 3.0}, "Prey": {"hp": 20.0}}),"#,
        "",
    );
    // h: 1 rad (4 + 4 + 40); p börjar vid 4 + 48 = 52, rad 0 translation.x vid 52 + 4 + 4 + 4.
    let script = Script::default().patch_f32(12, 11.0).patch_f32(64, 55.0);
    let (mut rt, _) = runtime(&desc(queries), &[(0, script)], &scene);
    rt.step(0.0).unwrap();
    let mut xs: Vec<f32> = rt
        .world_mut()
        .query::<&Transform>()
        .iter(rt.world())
        .map(|t| t.translation.x)
        .collect();
    xs.sort_by(f32::total_cmp);
    assert_eq!(xs, vec![11.0, 55.0]);
}

#[test]
fn a_command_may_despawn_an_entity_from_any_query() {
    // Första körningen ger id:n; tilldelningen är deterministisk, så en ny runtime får samma.
    let (mut rt, rec) = runtime(&desc(TWO), &[], &scene());
    rt.step(0.0).unwrap();
    let s = sections(&rec.input(0), 2);
    let prey_only = s[1].iter().find(|r| r.1 == 10.0).unwrap().0; // entitet 1

    let script = Script::default().commands(&[1, 1, prey_only]);
    let (mut rt, _) = runtime(&desc(TWO), &[(0, script)], &scene());
    rt.step(0.0).unwrap();
    assert_eq!(values(rt.world_mut(), "Prey", "hp"), vec![20.0]);
    assert_eq!(values(rt.world_mut(), "Hunter", "speed"), vec![2.0, 3.0]);
}
