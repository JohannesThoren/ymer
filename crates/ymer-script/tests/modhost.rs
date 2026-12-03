use ymer_mod::{Limits, ScriptError, ScriptHost};
use ymer_script::ModHost;

const WASM: &[u8] = include_bytes!("../../../assets/script_host.wasm");

fn host() -> ModHost {
    ModHost::new(WASM, Limits::default()).unwrap()
}

#[test]
fn call_roundtrips_json() {
    let mut h = host();
    h.load(
        "a.ts",
        "export function dubbla(a: { x: number }) { return { x: a.x * 2 }; }",
    )
    .unwrap();
    assert_eq!(h.call("dubbla", r#"{"x":2}"#).unwrap(), r#"{"x":4}"#);
}

#[test]
fn typescript_types_are_stripped() {
    let mut h = host();
    h.load(
        "t.ts",
        "interface P { n: number }\nfunction f(p: P): number { return p.n + 1; }\nexport function g(p: P): number { return f(p); }",
    )
    .unwrap();
    assert_eq!(h.call("g", r#"{"n":41}"#).unwrap(), "42");
}

#[test]
fn undefined_result_becomes_null() {
    let mut h = host();
    h.load("n.ts", "export function nada() {}").unwrap();
    assert_eq!(h.call("nada", "null").unwrap(), "null");
}

#[test]
fn unknown_function_is_reported() {
    let mut h = host();
    h.load("a.ts", "export function a() { return 1; }").unwrap();
    assert_eq!(
        h.call("finns_inte", "null"),
        Err(ScriptError::NoSuchFunction("finns_inte".into()))
    );
}

#[test]
fn syntax_error_is_a_load_error() {
    let mut h = host();
    let err = h.load("kass.ts", "function (").unwrap_err();
    assert!(matches!(err, ScriptError::Load(_)), "{err:?}");
}

#[test]
fn script_exception_is_a_runtime_error_with_message() {
    let mut h = host();
    h.load(
        "b.ts",
        "export function bom() { throw new Error('smäll'); }",
    )
    .unwrap();
    match h.call("bom", "null") {
        Err(ScriptError::Runtime(m)) => assert!(m.contains("smäll"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn invalid_json_args_are_rejected_before_running() {
    let mut h = host();
    h.load("a.ts", "export function a(x: any) { return x; }")
        .unwrap();
    assert!(matches!(
        h.call("a", "{inte json"),
        Err(ScriptError::InvalidJson(_))
    ));
}

#[test]
fn a_later_load_replaces_functions_and_keeps_others() {
    let mut h = host();
    h.load(
        "a.ts",
        "export function en() { return 1; }\nexport function tva() { return 2; }",
    )
    .unwrap();
    h.load("b.ts", "export function en() { return 10; }")
        .unwrap();
    assert_eq!(h.call("en", "null").unwrap(), "10");
    assert_eq!(h.call("tva", "null").unwrap(), "2");
}

#[test]
fn a_failing_load_keeps_the_previous_scripts() {
    let mut h = host();
    h.load("a.ts", "export function en() { return 1; }")
        .unwrap();
    assert!(h.load("b.ts", "export function (").is_err());
    assert_eq!(h.call("en", "null").unwrap(), "1");
}

#[test]
fn infinite_loop_times_out_and_host_recovers() {
    let mut h = ModHost::new(
        WASM,
        Limits {
            fuel: 5_000_000,
            ..Limits::default()
        },
    )
    .unwrap();
    h.load(
        "l.ts",
        "export function loopa() { while (true) {} }\nexport function ok() { return 7; }",
    )
    .unwrap();
    assert_eq!(h.call("loopa", "null"), Err(ScriptError::Timeout));
    assert_eq!(
        h.call("ok", "null").unwrap(),
        "7",
        "värden ska fungera efter timeout"
    );
    assert_eq!(
        h.call("loopa", "null"),
        Err(ScriptError::Timeout),
        "och kunna avbryta igen"
    );
}

#[test]
fn memory_bomb_is_out_of_memory_and_host_recovers() {
    let mut h = ModHost::new(
        WASM,
        Limits {
            memory_bytes: 24 * 1024 * 1024,
            // Rejält med bränsle, så att det är minnet som stoppar skriptet.
            fuel: 20_000_000_000,
        },
    )
    .unwrap();
    h.load(
        "m.ts",
        "export function bomb() { const a: string[] = []; for (let i = 0; i < 1e9; i++) a.push('x'.repeat(1000) + i); return a.length; }\nexport function ok() { return 3; }",
    )
    .unwrap();
    assert_eq!(h.call("bomb", "null"), Err(ScriptError::OutOfMemory));
    assert_eq!(h.call("ok", "null").unwrap(), "3");
}

#[test]
fn state_in_globals_persists_between_calls() {
    let mut h = host();
    h.load(
        "s.ts",
        "let n = 0;\nexport function plus() { n += 1; return n; }",
    )
    .unwrap();
    assert_eq!(h.call("plus", "null").unwrap(), "1");
    assert_eq!(h.call("plus", "null").unwrap(), "2");
}

// ---- granskningens fynd ------------------------------------------------

#[test]
fn many_calls_do_not_exhaust_memory() {
    // Före fixen läckte varje anrop sin argumentbuffert: 4 KB × 20 000 = 80 MB > 32 MiB.
    let mut h = host();
    h.load("e.ts", "export function echo(a: unknown) { return a; }")
        .unwrap();
    let arg = format!("\"{}\"", "x".repeat(4000));
    for i in 0..20_000 {
        assert_eq!(h.call("echo", &arg).unwrap().len(), 4002, "anrop {i}");
    }
}

#[test]
fn top_level_names_do_not_clash_between_scripts() {
    let mut h = host();
    h.load("a.ts", "const k = 1; export function ga() { return k; }")
        .unwrap();
    h.load("b.ts", "const k = 2; export function gb() { return k; }")
        .unwrap();
    assert_eq!(h.call("ga", "null").unwrap(), "1");
    assert_eq!(h.call("gb", "null").unwrap(), "2");
}

#[test]
fn reloading_the_same_name_replaces_it() {
    let mut h = host();
    for v in 0..200 {
        h.load(
            "a.ts",
            &format!("let v = {v}; export function ver() {{ return v; }}"),
        )
        .unwrap();
    }
    assert_eq!(h.call("ver", "null").unwrap(), "199");
}

#[test]
fn only_exported_script_functions_are_callable() {
    let mut h = host();
    h.load(
        "a.ts",
        "function hidden() { return 1; }\nexport function shown() { return hidden(); }",
    )
    .unwrap();
    assert_eq!(h.call("shown", "null").unwrap(), "1");
    for name in [
        "hidden",
        "parseInt",
        "eval",
        "constructor",
        "__engine_update_json",
    ] {
        assert_eq!(
            h.call(name, "null"),
            Err(ScriptError::NoSuchFunction(name.into())),
            "{name}"
        );
    }
}

#[test]
fn calling_before_any_load_is_no_such_function() {
    let mut h = host();
    assert_eq!(
        h.call("x", "null"),
        Err(ScriptError::NoSuchFunction("x".into()))
    );
}

#[test]
fn a_script_throwing_the_words_out_of_memory_is_just_a_runtime_error() {
    let mut h = host();
    h.load(
        "a.ts",
        "let n = 0;\nexport function inc() { return ++n; }\nexport function bad() { throw new Error('out of memory'); }",
    )
    .unwrap();
    assert_eq!(h.call("inc", "null").unwrap(), "1");
    assert!(matches!(
        h.call("bad", "null"),
        Err(ScriptError::Runtime(_))
    ));
    assert_eq!(h.call("inc", "null").unwrap(), "2", "inget återställdes");
}

#[test]
fn real_out_of_memory_while_parsing_arguments_is_out_of_memory() {
    let mut h = ModHost::new(
        WASM,
        Limits {
            memory_bytes: 24 * 1024 * 1024,
            fuel: 20_000_000_000,
        },
    )
    .unwrap();
    h.load(
        "a.ts",
        "export function len(a: string) { return a.length; }\nexport function ok() { return 5; }",
    )
    .unwrap();
    let huge = format!("\"{}\"", "y".repeat(20 * 1024 * 1024));
    assert_eq!(h.call("len", &huge), Err(ScriptError::OutOfMemory));
    assert_eq!(h.call("ok", "null").unwrap(), "5", "värden återhämtar sig");
}

#[test]
fn a_failing_top_level_keeps_the_earlier_scripts_callable() {
    let mut h = host();
    h.load("a.ts", "export function one() { return 1; }")
        .unwrap();
    assert!(
        h.load(
            "b.ts",
            "throw new Error('hej'); export function two() { return 2; }"
        )
        .is_err()
    );
    assert_eq!(h.call("one", "null").unwrap(), "1");
    assert_eq!(
        h.call("two", "null"),
        Err(ScriptError::NoSuchFunction("two".into()))
    );
}

#[test]
fn repeated_timeouts_switch_the_script_off_and_a_success_resets_the_count() {
    let mut h = ModHost::new(
        WASM,
        Limits {
            fuel: 5_000_000,
            ..Limits::default()
        },
    )
    .unwrap();
    h.load(
        "l.ts",
        "export function loopa() { while (true) {} }\nexport function ok() { return 7; }",
    )
    .unwrap();
    // Ett lyckat anrop emellan nollställer räknaren.
    for _ in 0..4 {
        assert_eq!(h.call("loopa", "null"), Err(ScriptError::Timeout));
    }
    assert_eq!(h.call("ok", "null").unwrap(), "7");
    for _ in 0..5 {
        assert_eq!(h.call("loopa", "null"), Err(ScriptError::Timeout));
    }
    // Femte felet i rad: avstängd, och inget bränsle går åt längre.
    match h.call("ok", "null") {
        Err(ScriptError::Runtime(m)) => assert!(m.contains("avstängt"), "{m}"),
        other => panic!("väntade avstängt, fick {other:?}"),
    }
}
