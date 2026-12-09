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
