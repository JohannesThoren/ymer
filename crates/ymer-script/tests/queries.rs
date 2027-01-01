//! E-6: flera frågor i ett system (`queries` i `Description.systems[]`).

use ymer_script::{Description, ENGINE_COMPONENT_FLAG};

const DESC: &str = r#"{"components":[
 {"name":"Hunter","fields":[{"name":"speed","type":"f32"}]},
 {"name":"Prey","fields":[{"name":"hp","type":"f32"},{"name":"tag","type":"u32"}]}],
 "systems":[
  {"id":0,"name":"chase","queries":[
     {"name":"hunters","reads":["Hunter"],"writes":["Transform"]},
     {"name":"prey","reads":["Prey","Transform"],"writes":["Prey"]}]},
  {"id":1,"name":"old","reads":["Hunter"],"writes":["Prey"]}]}"#;

fn err_of(json: &str) -> String {
    format!("{:#}", Description::from_json(json.as_bytes()).unwrap_err())
}

#[test]
fn queries_parse_in_declaration_order() {
    let d = Description::from_json(DESC.as_bytes()).unwrap();
    let sys = &d.systems[0];
    let qs = sys.queries();
    assert_eq!(qs.len(), 2);
    assert_eq!(qs[0].name, "hunters");
    assert_eq!(qs[1].name, "prey");
    let t = ENGINE_COMPONENT_FLAG as usize;
    assert_eq!(d.query_columns(sys, &qs[0]).unwrap(), vec![0, t]);
    assert_eq!(d.query_columns(sys, &qs[1]).unwrap(), vec![1, t]);
    assert_eq!(d.query_row_size(sys, &qs[0]).unwrap(), 4 + 4 + 40);
    assert_eq!(d.query_row_size(sys, &qs[1]).unwrap(), 4 + 8 + 40);
}

#[test]
fn old_reads_and_writes_are_query_zero() {
    let d = Description::from_json(DESC.as_bytes()).unwrap();
    let sys = &d.systems[1];
    let qs = sys.queries();
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].reads, ["Hunter"]);
    assert_eq!(qs[0].writes, ["Prey"]);
    assert_eq!(
        d.query_columns(sys, &qs[0]).unwrap(),
        d.system_columns(sys).unwrap()
    );
}

#[test]
fn a_description_round_trips_through_json_with_queries() {
    let d = Description::from_json(DESC.as_bytes()).unwrap();
    let json = serde_json::to_vec(&d).unwrap();
    assert_eq!(Description::from_json(&json).unwrap(), d);
    // Ett gammalt system får ingen `queries`-nyckel när det skrivs ut igen.
    let text = String::from_utf8(json).unwrap();
    assert_eq!(text.matches("\"queries\"").count(), 1, "{text}");
}

#[test]
fn reads_together_with_queries_is_an_error_naming_the_system() {
    let e = err_of(
        r#"{"components":[{"name":"A","fields":[]}],"systems":[
        {"id":0,"name":"mixed","reads":["A"],"queries":[{"name":"q","reads":["A"]}]}]}"#,
    );
    assert!(e.contains("mixed") && e.contains("queries"), "{e}");
}

#[test]
fn an_empty_query_list_is_an_error() {
    let e = err_of(r#"{"components":[],"systems":[{"id":0,"name":"none","queries":[]}]}"#);
    assert!(e.contains("none"), "{e}");
}

#[test]
fn query_names_must_be_unique_and_non_empty() {
    let e = err_of(
        r#"{"components":[{"name":"A","fields":[]}],"systems":[
        {"id":0,"name":"dup","queries":[{"name":"q","reads":["A"]},{"name":"q","reads":["A"]}]}]}"#,
    );
    assert!(e.contains("dup") && e.contains("\"q\""), "{e}");
    let e = err_of(
        r#"{"components":[{"name":"A","fields":[]}],"systems":[
        {"id":0,"name":"anon","queries":[{"reads":["A"]}]}]}"#,
    );
    assert!(e.contains("anon"), "{e}");
}

#[test]
fn unknown_component_in_a_query_names_system_and_query() {
    let e = err_of(
        r#"{"components":[],"systems":[
        {"id":0,"name":"sys","queries":[{"name":"qq","reads":["Nope"]}]}]}"#,
    );
    assert!(
        e.contains("sys") && e.contains("qq") && e.contains("Nope"),
        "{e}"
    );
}

// ------------------------------------------------------------ E-7: filter och markörer

const FILTERS: &str = r#"{"components":[
 {"name":"Alive","fields":[]},
 {"name":"Dead","fields":[]},
 {"name":"Hp","fields":[{"name":"v","type":"f32"}]}],
 "systems":[
  {"id":0,"name":"f","queries":[
     {"name":"q","reads":["Hp"],"with":["Alive","Transform"],"without":["Dead"],"optional":["Sprite","Alive"]}]}]}"#;

#[test]
fn marker_components_have_no_fields_and_no_bytes() {
    let d = Description::from_json(FILTERS.as_bytes()).unwrap();
    assert_eq!(d.components[0].size_bytes(), 0);
    assert!(d.components[0].fields.is_empty());
}

#[test]
fn optional_columns_come_last_and_add_a_presence_mask() {
    let d = Description::from_json(FILTERS.as_bytes()).unwrap();
    let sys = &d.systems[0];
    let q = &sys.queries()[0];
    assert_eq!(q.with, ["Alive", "Transform"]);
    assert_eq!(q.without, ["Dead"]);
    assert_eq!(q.optional, ["Sprite", "Alive"]);
    let s = (ENGINE_COMPONENT_FLAG | 1) as usize;
    // reads (Hp), sedan optional som inte redan är kolumner (Sprite, Alive).
    assert_eq!(d.query_columns(sys, q).unwrap(), vec![2, s, 0]);
    // id + mask + Hp + Sprite + Alive (0 byte)
    assert_eq!(d.query_row_size(sys, q).unwrap(), 4 + 4 + 4 + 44);
}

#[test]
fn filters_round_trip_and_are_left_out_when_empty() {
    let d = Description::from_json(FILTERS.as_bytes()).unwrap();
    let json = serde_json::to_string(&d).unwrap();
    assert_eq!(Description::from_json(json.as_bytes()).unwrap(), d);
    let plain = Description::from_json(DESC.as_bytes()).unwrap();
    let json = serde_json::to_string(&plain).unwrap();
    assert!(
        !json.contains("\"with\"") && !json.contains("\"optional\""),
        "{json}"
    );
}

fn filter_err(query: &str) -> String {
    err_of(&format!(
        r#"{{"components":[{{"name":"A","fields":[]}},{{"name":"B","fields":[]}}],
        "systems":[{{"id":0,"name":"sys","queries":[{query}]}}]}}"#
    ))
}

#[test]
fn unknown_filter_names_are_errors_naming_system_and_query() {
    for q in [
        r#"{"name":"qq","with":["Nope"]}"#,
        r#"{"name":"qq","without":["Nope"]}"#,
        r#"{"name":"qq","optional":["Nope"]}"#,
    ] {
        let e = filter_err(q);
        assert!(
            e.contains("sys") && e.contains("qq") && e.contains("Nope"),
            "{e}"
        );
    }
}

#[test]
fn contradictory_filters_are_errors() {
    let e = filter_err(r#"{"name":"qq","with":["A"],"without":["A"]}"#);
    assert!(e.contains("\"A\"") && e.contains("without"), "{e}");
    let e = filter_err(r#"{"name":"qq","reads":["A"],"without":["A"]}"#);
    assert!(e.contains("\"A\"") && e.contains("without"), "{e}");
    let e = filter_err(r#"{"name":"qq","optional":["A"],"without":["A"]}"#);
    assert!(e.contains("\"A\"") && e.contains("without"), "{e}");
}

#[test]
fn at_most_32_optional_columns() {
    let names: Vec<String> = (0..33).map(|i| format!("\"C{i}\"")).collect();
    let comps: Vec<String> = (0..33)
        .map(|i| format!(r#"{{"name":"C{i}","fields":[]}}"#))
        .collect();
    let e = err_of(&format!(
        r#"{{"components":[{}],"systems":[{{"id":0,"name":"many","queries":[{{"name":"q","optional":[{}]}}]}}]}}"#,
        comps.join(","),
        names.join(",")
    ));
    assert!(e.contains("many") && e.contains("32"), "{e}");
}

#[test]
fn every_defaults_to_one_and_parses() {
    let json = r#"{"components":[],"systems":[
      {"id":0,"name":"a"},{"id":1,"name":"b","every":4}]}"#;
    let d = Description::from_json(json.as_bytes()).unwrap();
    assert_eq!(d.systems[0].every, 1);
    assert_eq!(d.systems[1].every, 4);
    let zero = r#"{"components":[],"systems":[{"id":0,"name":"a","every":0}]}"#;
    let d = Description::from_json(zero.as_bytes()).unwrap();
    assert_eq!(d.systems[0].every, 1, "0 behandlas som 1");
}

#[test]
fn a_query_is_not_required_unless_it_says_so() {
    let json = r#"{"components":[{"name":"Health","fields":[{"name":"current","type":"i32"}]}],"systems":[
      {"id":0,"name":"s","queries":[{"name":"a","reads":["Health"]},{"name":"b","reads":["Health"],"required":true}]}]}"#;
    let d = Description::from_json(json.as_bytes()).unwrap();
    let q = d.systems[0].queries.as_ref().unwrap();
    assert!(!q[0].required);
    assert!(q[1].required);
}
