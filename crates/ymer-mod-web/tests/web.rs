#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;
use ymer_mod::{ScriptError, ScriptHost};
use ymer_mod_web::WebModHost;

fn host() -> WebModHost {
    WebModHost::new()
}

#[wasm_bindgen_test]
fn an_exported_function_is_called_with_json_in_and_json_out() {
    let mut h = host();
    h.load(
        "m/a.ts",
        "export function add(a: {x: number, y: number}): number { return a.x + a.y; }",
    )
    .unwrap();
    assert_eq!(h.call("add", r#"{"x":2,"y":3}"#).unwrap(), "5");
}

#[wasm_bindgen_test]
fn only_exported_functions_can_be_called() {
    let mut h = host();
    h.load(
        "m/a.js",
        "function hidden(){return 1} export function shown(){return 2}",
    )
    .unwrap();
    assert_eq!(h.call("shown", "null").unwrap(), "2");
    assert!(matches!(
        h.call("hidden", "null"),
        Err(ScriptError::NoSuchFunction(_))
    ));
    assert!(matches!(
        h.call("nope", "null"),
        Err(ScriptError::NoSuchFunction(_))
    ));
}

#[wasm_bindgen_test]
fn an_undefined_result_is_json_null() {
    let mut h = host();
    h.load("m/a.js", "export function f(){}").unwrap();
    assert_eq!(h.call("f", "null").unwrap(), "null");
}

#[wasm_bindgen_test]
fn a_thrown_error_is_a_runtime_error_with_its_message() {
    let mut h = host();
    h.load("m/a.js", "export function f(){ throw new Error('kaboom') }")
        .unwrap();
    match h.call("f", "null") {
        Err(ScriptError::Runtime(m)) => assert!(m.contains("kaboom"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[wasm_bindgen_test]
fn bad_arguments_are_invalid_json_and_a_syntax_error_is_a_load_error() {
    let mut h = host();
    h.load("m/a.js", "export function f(x){return x}").unwrap();
    assert!(matches!(
        h.call("f", "{nope"),
        Err(ScriptError::InvalidJson(_))
    ));
    assert!(matches!(
        h.load("m/b.js", "export function ("),
        Err(ScriptError::Load(_))
    ));
    // En misslyckad inläsning skadar inte de som redan finns.
    assert_eq!(h.call("f", "7").unwrap(), "7");
}

#[wasm_bindgen_test]
fn a_result_that_is_not_json_serialisable_is_invalid_json() {
    let mut h = host();
    h.load(
        "m/a.js",
        "export function f(){ const a = {}; a.a = a; return a }",
    )
    .unwrap();
    assert!(matches!(
        h.call("f", "null"),
        Err(ScriptError::InvalidJson(_))
    ));
}

#[wasm_bindgen_test]
fn the_same_name_replaces_the_old_script() {
    let mut h = host();
    h.load("m/a.js", "export function f(){return 1}").unwrap();
    h.load("m/a.js", "export function f(){return 2}").unwrap();
    assert_eq!(h.call("f", "null").unwrap(), "2");
}

#[wasm_bindgen_test]
fn two_scripts_may_use_the_same_top_level_names() {
    let mut h = host();
    h.load("a/x.js", "const n = 'a'; export function fa(){return n}")
        .unwrap();
    h.load("b/x.js", "const n = 'b'; export function fb(){return n}")
        .unwrap();
    assert_eq!(h.call("fa", "null").unwrap(), r#""a""#);
    assert_eq!(h.call("fb", "null").unwrap(), r#""b""#);
}

#[wasm_bindgen_test]
fn scripts_do_not_see_the_page_or_the_network() {
    let mut h = host();
    h.load(
        "m/a.js",
        "export function f(){ return [typeof fetch, typeof document, typeof window, typeof globalThis, typeof eval, typeof Function] }",
    )
    .unwrap();
    let out = h.call("f", "null").unwrap();
    assert_eq!(
        out,
        r#"["undefined","undefined","undefined","undefined","undefined","undefined"]"#
    );
}

#[wasm_bindgen_test]
fn state_survives_between_calls() {
    let mut h = host();
    h.load(
        "m/a.js",
        "let n = 0; export function bump(){ n += 1; return n }",
    )
    .unwrap();
    assert_eq!(h.call("bump", "null").unwrap(), "1");
    assert_eq!(h.call("bump", "null").unwrap(), "2");
}

#[wasm_bindgen_test]
fn exports_via_a_list_and_with_a_rename_work() {
    let mut h = host();
    h.load(
        "m/a.ts",
        "function a(){return 1} function b(){return 2} export { a, b as c }",
    )
    .unwrap();
    assert_eq!(h.call("a", "null").unwrap(), "1");
    assert_eq!(h.call("c", "null").unwrap(), "2");
}
