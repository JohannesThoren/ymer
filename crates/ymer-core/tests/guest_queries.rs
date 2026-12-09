//! Gästsidan av E-6 (flera frågor per system). Ren Rust över bytes, ingen wasm.

use ymer_core::guest::{FieldType, ModuleBuilder, Query, Value};

fn le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn lef(v: f32) -> [u8; 4] {
    v.to_le_bytes()
}

fn module() -> ModuleBuilder {
    let mut m = ModuleBuilder::new();
    m.component("Hunter", &[("speed", FieldType::F32)], "{}");
    m.component("Prey", &[("hp", FieldType::F32)], "{}");
    m
}

#[test]
fn queries_are_described_in_declaration_order() {
    let mut m = module();
    m.system_queries(
        3,
        "chase",
        &[
            Query::new("hunters").reads(&["Hunter"]).writes(&["Hunter"]),
            Query::new("prey").reads(&["Prey"]),
        ],
        |_, _| {},
    );
    let json = m.description_json();
    assert!(
        json.contains(concat!(
            r#"{"id":3,"name":"chase","queries":["#,
            r#"{"name":"hunters","reads":["Hunter"],"writes":["Hunter"]},"#,
            r#"{"name":"prey","reads":["Prey"],"writes":[]}]}"#
        )),
        "{json}"
    );
}

/// Två sektioner: hunters (id 5 speed 2.0; id 6 speed 3.0) och prey (id 6 hp 10.0).
fn input() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend(le(2));
    v.extend(le(5));
    v.extend(lef(2.0));
    v.extend(le(6));
    v.extend(lef(3.0));
    v.extend(le(1));
    v.extend(le(6));
    v.extend(lef(10.0));
    v
}

#[test]
fn each_query_gets_its_own_rows_and_the_output_keeps_the_sections() {
    let mut m = module();
    m.system_queries(
        0,
        "chase",
        &[
            Query::new("hunters").reads(&["Hunter"]),
            Query::new("prey").writes(&["Prey"]),
        ],
        |dt, qs| {
            assert_eq!(qs.len(), 2);
            let (hunters, prey) = qs.split_at_mut(1);
            let (hunters, prey) = (&hunters[0], &mut prey[0]);
            assert_eq!(hunters.name(), "hunters");
            assert_eq!(prey.name(), "prey");
            assert_eq!(hunters.len(), 2);
            assert_eq!(hunters.entity(1), 6);
            let speed = hunters.field("Hunter", "speed");
            let hp = prey.field("Prey", "hp");
            let total: f32 = (0..hunters.len()).map(|r| hunters.get_f32(r, speed)).sum();
            let v = prey.get_f32(0, hp);
            prey.set_f32(0, hp, v - total * dt);
            prey.despawn(hunters.entity(0));
        },
    );
    let out = m.run_system(0, 1.0, &input()).unwrap();
    let mut want = input();
    let n = want.len();
    want[n - 4..].copy_from_slice(&lef(5.0));
    want.extend(le(1)); // command_count
    want.extend(le(1)); // despawn
    want.extend(le(5));
    assert_eq!(out, want);
}

#[test]
fn query_index_by_name() {
    let mut m = module();
    m.system_queries(
        0,
        "s",
        &[
            Query::new("hunters").reads(&["Hunter"]),
            Query::new("prey").reads(&["Prey"]),
        ],
        |_, qs| {
            let prey = ymer_core::guest::query_index(qs, "prey");
            assert_eq!(prey, 1);
            assert_eq!(qs[prey].len(), 1);
        },
    );
    m.run_system(0, 0.0, &input()).unwrap();
}

#[test]
fn commands_from_several_queries_are_kept_in_query_order() {
    let mut m = module();
    m.system_queries(
        0,
        "s",
        &[
            Query::new("hunters").reads(&["Hunter"]),
            Query::new("prey").reads(&["Prey"]),
        ],
        |_, qs| {
            qs[1].despawn(6);
            qs[0]
                .spawn(&[("Prey", &[("hp", Value::F32(1.0))])])
                .unwrap();
        },
    );
    let out = m.run_system(0, 0.0, &input()).unwrap();
    let mut want = input();
    want.extend(le(2));
    want.extend(le(2)); // spawn (fråga 0 först)
    want.extend(le(1));
    want.extend(le(1));
    want.extend(lef(1.0));
    want.extend(le(1)); // despawn (fråga 1)
    want.extend(le(6));
    assert_eq!(out, want);
}

#[test]
fn a_short_or_long_input_is_an_error_not_a_panic() {
    let mut m = module();
    m.system_queries(
        0,
        "s",
        &[
            Query::new("hunters").reads(&["Hunter"]),
            Query::new("prey").reads(&["Prey"]),
        ],
        |_, _| {},
    );
    let full = input();
    assert!(m.run_system(0, 0.0, &full[..full.len() - 4]).is_err());
    let mut long = full.clone();
    long.extend(le(0));
    assert!(m.run_system(0, 0.0, &long).is_err());
}

#[test]
#[should_panic(expected = "Nope")]
fn an_unknown_component_in_a_query_panics() {
    module().system_queries(0, "s", &[Query::new("q").reads(&["Nope"])], |_, _| {});
}

#[test]
#[should_panic(expected = "två gånger")]
fn duplicate_query_names_panic() {
    module().system_queries(
        0,
        "s",
        &[Query::new("q").reads(&["Prey"]), Query::new("q")],
        |_, _| {},
    );
}
