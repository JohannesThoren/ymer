//! E-7: `with`, `without`, `optional` och markörkomponenter (noll fält) mot en riktig värld.

#[path = "support/recorder.rs"]
mod support;

use bevy_ecs::prelude::*;
use support::{Script, runtime, u32s};
use ymer_core::Transform;
use ymer_scene::{DynamicComponent, DynamicValue};

const T: &str =
    "(translation: (%X%, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";
const S: &str = r#"(texture: "", size: (1.0, 1.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0), columns: 1, rows: 1, index: 0, flip_x: false, flip_y: false)"#;

fn scene() -> String {
    let t = |x: f32| T.replace("%X%", &format!("{x:?}"));
    format!(
        r#"(entities: [
  (id: 0, components: {{"Transform": {a}}}, dynamic: {{"Hp": {{"v": 1.0}}, "Alive": {{}}}}),
  (id: 1, components: {{"Transform": {b}, "Sprite": {S}}}, dynamic: {{"Hp": {{"v": 2.0}}, "Alive": {{}}, "Dead": {{}}}}),
  (id: 2, components: {{}}, dynamic: {{"Hp": {{"v": 3.0}}}}),
  (id: 3, components: {{"Sprite": {S}}}, dynamic: {{}}),
])"#,
        a = t(10.0),
        b = t(20.0),
    )
}

fn desc(query: &str) -> String {
    format!(
        r#"{{"components":[
 {{"name":"Alive","fields":[]}},
 {{"name":"Dead","fields":[]}},
 {{"name":"Hp","fields":[{{"name":"v","type":"f32"}}]}}],
 "systems":[{{"id":0,"name":"f","queries":[{query}]}}]}}"#
    )
}

/// Raderna i en blob med en sektion, som ord (`stride` byte per rad).
fn rows(blob: &[u8], stride: usize) -> Vec<Vec<u32>> {
    let w = u32s(blob);
    let n = w[0] as usize;
    assert_eq!(blob.len(), 4 + n * stride, "{w:?}");
    w[1..].chunks(stride / 4).map(<[u32]>::to_vec).collect()
}

/// Hp-värdena (andra ordet i varje rad) som en query ger, sorterade.
fn hp_of(query: &str) -> Vec<f32> {
    let (mut rt, rec) = runtime(&desc(query), &[], &scene());
    rt.step(0.0).unwrap();
    let mut v: Vec<f32> = rows(&rec.input(0), 8)
        .iter()
        .map(|r| f32::from_bits(r[1]))
        .collect();
    v.sort_by(f32::total_cmp);
    v
}

fn hp_values(world: &mut World) -> Vec<f32> {
    let mut q = world.query::<&DynamicComponent>();
    let mut v: Vec<f32> = q
        .iter(world)
        .filter_map(|dc| match dc.get("Hp")?.get("v")? {
            DynamicValue::F32(x) => Some(*x),
            _ => None,
        })
        .collect();
    v.sort_by(f32::total_cmp);
    v
}

#[test]
fn with_a_marker_selects_only_marked_entities() {
    assert_eq!(
        hp_of(r#"{"name":"q","reads":["Hp"],"with":["Alive"]}"#),
        vec![1.0, 2.0]
    );
}

#[test]
fn without_a_marker_excludes_marked_entities() {
    assert_eq!(
        hp_of(r#"{"name":"q","reads":["Hp"],"without":["Dead"]}"#),
        vec![1.0, 3.0]
    );
}

#[test]
fn filters_combine_and_may_name_engine_components() {
    assert_eq!(
        hp_of(r#"{"name":"q","reads":["Hp"],"with":["Alive","Transform"],"without":["Dead"]}"#),
        vec![1.0]
    );
    assert_eq!(
        hp_of(r#"{"name":"q","reads":["Hp"],"with":["Sprite"]}"#),
        vec![2.0]
    );
    assert_eq!(
        hp_of(r#"{"name":"q","reads":["Hp"],"without":["Transform"]}"#),
        vec![3.0]
    );
}

const OPT: &str = r#"{"name":"q","reads":["Hp"],"writes":["Transform"],"optional":["Transform"]}"#;
/// id, mask, Hp, Transform (40)
const OPT_STRIDE: usize = 4 + 4 + 4 + 40;

#[test]
fn optional_columns_carry_a_mask_and_zeros_when_absent() {
    let (mut rt, rec) = runtime(&desc(OPT), &[], &scene());
    rt.step(0.0).unwrap();
    let rows = rows(&rec.input(0), OPT_STRIDE);
    assert_eq!(rows.len(), 3, "alla entiteter med Hp");
    for r in &rows {
        let hp = f32::from_bits(r[2]);
        let x = f32::from_bits(r[3]);
        match hp {
            1.0 => assert_eq!((r[1], x), (1, 10.0)),
            2.0 => assert_eq!((r[1], x), (1, 20.0)),
            3.0 => {
                assert_eq!(r[1], 0, "ingen Transform: biten är 0");
                assert!(r[3..].iter().all(|w| *w == 0), "nollor: {r:?}");
            }
            other => panic!("oväntad rad {other}"),
        }
    }
}

#[test]
fn writes_to_an_optional_column_apply_only_where_it_exists() {
    let (mut rt, rec) = runtime(&desc(OPT), &[], &scene());
    rt.step(0.0).unwrap();
    let before = rows(&rec.input(0), OPT_STRIDE);
    // Skriv translation.x = 7 på varje rad (även den utan Transform, vars rotation är noll:
    // den raden får inte avkodas eller läggas till).
    let mut script = Script::default();
    for row in 0..before.len() {
        script = script.patch_f32((4 + row * OPT_STRIDE + 12) as u32, 7.0);
    }
    let (mut rt, _) = runtime(&desc(OPT), &[(0, script)], &scene());
    rt.step(0.0).unwrap();
    let xs: Vec<f32> = rt
        .world_mut()
        .query::<&Transform>()
        .iter(rt.world())
        .map(|t| t.translation.x)
        .collect();
    assert_eq!(xs, vec![7.0, 7.0]);
    let without = rt
        .world_mut()
        .query_filtered::<&DynamicComponent, Without<Transform>>()
        .iter(rt.world())
        .filter(|dc| dc.get("Hp").is_some())
        .count();
    assert_eq!(without, 1, "Transform lades inte till");
}

#[test]
fn a_query_with_only_without_gets_entities_with_engine_components_too() {
    let (mut rt, rec) = runtime(&desc(r#"{"name":"q","without":["Hp"]}"#), &[], &scene());
    rt.step(0.0).unwrap();
    // Bara entitet 3 (Sprite, inga modulkomponenter); inga resurser.
    assert_eq!(rows(&rec.input(0), 4).len(), 1);
}

#[test]
fn a_marker_can_be_spawned_and_matched() {
    // spawn: Alive (index 0, inga bytes) och Hp (index 2) = 42.0
    let script = Script::default().commands(&[1, 2, 2, 0, 2, 42.0f32.to_bits()]);
    let (mut rt, _) = runtime(
        &desc(r#"{"name":"q","reads":["Hp"],"with":["Alive"]}"#),
        &[(0, script)],
        &scene(),
    );
    rt.step(0.0).unwrap();
    assert_eq!(hp_values(rt.world_mut()), vec![1.0, 2.0, 3.0, 42.0]);
    let marked = rt
        .world_mut()
        .query::<&DynamicComponent>()
        .iter(rt.world())
        .filter(|dc| dc.get("Alive").is_some())
        .count();
    assert_eq!(marked, 3);
}

#[test]
fn markers_survive_save_and_load_scene() {
    let q = r#"{"name":"q","reads":["Hp"],"with":["Alive"]}"#;
    let (mut rt, rec) = runtime(&desc(q), &[], &scene());
    let saved = rt.save_scene();
    let text = saved.to_ron().unwrap();
    assert!(text.contains("\"Alive\""), "{text}");
    rt.load_scene(ymer_scene::Scene::from_ron(&text).unwrap())
        .unwrap();
    rt.step(0.0).unwrap();
    assert_eq!(rows(&rec.input(0), 8).len(), 2);
}
