//! `ymer_ui`: the optional UI export (docs/abi.md, "UI export"). Hand-written WAT modules.

use ymer_script::{GameModule, UiInput, encode_ui_input};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[],"systems":[]}"#;

/// A module with the mandatory exports plus an optional `ymer_ui` whose body is `ui`
/// (params $dt f32, $ptr i32, $len i32; result i64). JSON description at 1024, `blob` at 2048.
fn guest(ui: Option<&str>, blob: &[u8]) -> Vec<u8> {
    let ui_fn = ui
        .map(|body| {
            format!(
                r#"(func (export "ymer_ui") (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
                {body})"#
            )
        })
        .unwrap_or_default();
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (data (i32.const 2048) "{blob}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0))
  {ui_fn})"#,
        json = esc(DESC.as_bytes()),
        blob = esc(blob),
        jlen = DESC.len(),
    )
    .into_bytes()
}

fn fixed(blob: &[u8]) -> GameModule {
    let body = format!(
        "(i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const {}))",
        blob.len()
    );
    GameModule::load(&guest(Some(&body), blob)).unwrap()
}

#[test]
fn ui_export_returns_the_blob_it_points_at() {
    let json = br#"{"version":1,"nodes":[{"kind":"label","text":"hi"}]}"#;
    let mut m = fixed(json);
    assert!(m.has_ui());
    let out = m
        .run_ui(0.016, &encode_ui_input(&UiInput::default()))
        .unwrap();
    assert_eq!(out.as_deref(), Some(&json[..]));
}

#[test]
fn absent_export_means_no_ui() {
    let mut m = GameModule::load(&guest(None, &[])).unwrap();
    assert!(!m.has_ui());
    assert_eq!(m.run_ui(0.016, &[]).unwrap(), None);
}

#[test]
fn empty_blob_is_an_empty_ui_not_an_error() {
    let mut m = GameModule::load(&guest(Some("(i64.const 0)"), &[])).unwrap();
    assert_eq!(m.run_ui(0.0, &[]).unwrap(), Some(Vec::new()));
}

#[test]
fn input_blob_layout_reaches_the_module() {
    // Echo: return the input blob itself.
    let body = "(i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
                        (i64.extend_i32_u (local.get $len)))";
    let mut m = GameModule::load(&guest(Some(body), &[])).unwrap();
    let clicked = vec!["reset".to_string(), "ok".to_string()];
    let input = encode_ui_input(&UiInput {
        viewport: [800.0, 600.0],
        scale: 2.0,
        clicked: &clicked,
        ..Default::default()
    });
    let echoed = m.run_ui(0.5, &input).unwrap().unwrap();
    assert_eq!(echoed, input);

    let mut expect = Vec::new();
    for f in [800.0f32, 600.0, 2.0] {
        expect.extend(f.to_le_bytes());
    }
    expect.extend(2u32.to_le_bytes());
    expect.extend(5u32.to_le_bytes());
    expect.extend(b"reset");
    expect.extend(2u32.to_le_bytes());
    expect.extend(b"ok");
    expect.extend(0u32.to_le_bytes()); // E-13: no text field changes
    assert_eq!(input, expect);
}

#[test]
fn ui_input_blob_ends_with_text_field_changes() {
    let changed = vec![("name".to_string(), "Åsa".to_string())];
    let input = encode_ui_input(&UiInput {
        viewport: [10.0, 20.0],
        scale: 1.0,
        clicked: &[],
        changed: &changed,
    });
    let mut expect = Vec::new();
    for f in [10.0f32, 20.0, 1.0] {
        expect.extend(f.to_le_bytes());
    }
    expect.extend(0u32.to_le_bytes()); // clicks
    expect.extend(1u32.to_le_bytes()); // changes
    expect.extend(4u32.to_le_bytes());
    expect.extend(b"name");
    expect.extend(4u32.to_le_bytes());
    expect.extend("Åsa".as_bytes());
    assert_eq!(input, expect);
}

#[test]
fn dt_is_passed() {
    // Store dt at 2048 as f32, return that 4-byte blob.
    let body = "(f32.store (i32.const 2048) (local.get $dt))
                (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const 4))";
    let mut m = GameModule::load(&guest(Some(body), &[0; 4])).unwrap();
    let out = m.run_ui(0.25, &[]).unwrap().unwrap();
    assert_eq!(f32::from_le_bytes(out.try_into().unwrap()), 0.25);
}

#[test]
fn pointer_outside_memory_is_an_error_not_a_panic() {
    let body = "(i64.or (i64.shl (i64.const 100000000) (i64.const 32)) (i64.const 8))";
    let mut m = GameModule::load(&guest(Some(body), &[])).unwrap();
    let err = format!("{:#}", m.run_ui(0.0, &[]).unwrap_err());
    assert!(err.contains("utanför"), "{err}");
}

#[test]
fn trap_names_the_export() {
    let mut m = GameModule::load(&guest(Some("unreachable"), &[])).unwrap();
    let err = format!("{:#}", m.run_ui(0.0, &[]).unwrap_err());
    assert!(err.contains("ymer_ui"), "{err}");
}

#[test]
fn ui_export_with_wrong_signature_is_refused_at_load() {
    let wat = String::from_utf8(guest(None, &[])).unwrap().replace(
        "(func (export \"ymer_run_system\")",
        "(func (export \"ymer_ui\") (param i32))\n  (func (export \"ymer_run_system\")",
    );
    let err = GameModule::load(wat.as_bytes()).err().unwrap();
    assert!(format!("{err:#}").contains("ymer_ui"), "{err:#}");
}
