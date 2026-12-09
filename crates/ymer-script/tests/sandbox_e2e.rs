//! End-to-end: the reference module `examples/sandbox`, compiled by rustc to
//! real wasm32, loaded by the host loader. Proves that `ymer_core::guest` and
//! `ymer-script` agree with `docs/abi.md` (the other tests use hand-written WAT).

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::OnceLock;
use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{Command, FieldType, GameModule, Scalar};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Builds the sandbox once per test run into its own target dir.
fn sandbox_wasm() -> &'static Path {
    static WASM: OnceLock<PathBuf> = OnceLock::new();
    WASM.get_or_init(|| {
        let target = std::env::var_os("SANDBOX_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp/sandbox-target"));
        let manifest = repo_root().join("examples/sandbox/Cargo.toml");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let out = Process::new(cargo)
            .args([
                "build",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                "--manifest-path",
            ])
            .arg(&manifest)
            .env("CARGO_TARGET_DIR", &target)
            .output()
            .expect("could not start cargo");
        assert!(
            out.status.success(),
            "building the sandbox failed (is the wasm32-unknown-unknown target installed?):\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        target.join("wasm32-unknown-unknown/release/sandbox.wasm")
    })
}

fn load() -> GameModule {
    GameModule::load(&std::fs::read(sandbox_wasm()).unwrap()).expect("module loads")
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn read_f32s(b: &[u8]) -> Vec<f32> {
    b.chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
fn description_lists_components_and_systems() {
    let m = load();
    let d = m.description();
    let names: Vec<&str> = d.components.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Position", "Velocity", "Lifetime"]);
    assert_eq!(
        d.components[0].fields[0].ty,
        FieldType::Array(Scalar::F32, 3)
    );
    assert_eq!(d.components[2].fields[0].ty, FieldType::Scalar(Scalar::F32));
    assert_eq!(d.components[0].size_bytes(), 12);

    let systems: Vec<(u32, &str)> = d.systems.iter().map(|s| (s.id, s.name.as_str())).collect();
    assert_eq!(
        systems,
        [(0, "movement"), (2, "sync_transform"), (1, "lifetime")]
    );
    assert_eq!(d.systems[0].reads, ["Velocity"]);
    assert_eq!(d.systems[0].writes, ["Position"]);
    // Column order: reads first, then writes not already read.
    assert_eq!(d.system_columns(&d.systems[0]).unwrap(), vec![1, 0]);
    assert_eq!(d.row_size(&d.systems[0]).unwrap(), 4 + 12 + 12);
}

#[test]
fn movement_system_moves_positions() {
    let mut m = load();
    let mut rows = RowsBuilder::new();
    // Column order: Velocity, Position.
    let mut a = f32s(&[1.0, 2.0, -4.0]);
    a.extend(f32s(&[10.0, 10.0, 10.0]));
    let mut b = f32s(&[0.0, 0.0, 8.0]);
    b.extend(f32s(&[-1.0, 0.5, 0.0]));
    rows.push(7, &a).unwrap();
    rows.push(9, &b).unwrap();
    let input = rows.finish();

    let out = m.run_system(0, 0.5, &input).unwrap();
    assert!(out.commands.is_empty());
    assert_eq!(out.rows.len(), input.len());
    let rows = parse_rows(&out.rows, 24).unwrap();
    assert_eq!(rows[0].0, 7);
    assert_eq!(rows[1].0, 9);
    assert_eq!(read_f32s(rows[0].1), [1.0, 2.0, -4.0, 10.5, 11.0, 8.0]);
    assert_eq!(read_f32s(rows[1].1), [0.0, 0.0, 8.0, -1.0, 0.5, 4.0]);
    assert!(m.take_logs().is_empty());
}

#[test]
fn lifetime_system_counts_down_and_despawns() {
    let mut m = load();
    let mut rows = RowsBuilder::new();
    rows.push(3, &f32s(&[2.0])).unwrap();
    rows.push(4, &f32s(&[0.25])).unwrap();
    let out = m.run_system(1, 0.5, &rows.finish()).unwrap();

    let parsed = parse_rows(&out.rows, 4).unwrap();
    assert_eq!(read_f32s(parsed[0].1), [1.5]);
    assert_eq!(read_f32s(parsed[1].1), [0.0]);
    assert_eq!(out.commands, vec![Command::Despawn { entity: 4 }]);
}

#[test]
fn empty_rows_and_unknown_system() {
    let mut m = load();
    let out = m
        .run_system(0, 0.016, &RowsBuilder::new().finish())
        .unwrap();
    assert_eq!(out.rows, 0u32.to_le_bytes());
    assert!(out.commands.is_empty());
    assert!(m.run_system(99, 0.0, &RowsBuilder::new().finish()).is_err());
}

#[test]
fn repeated_runs_do_not_leak_or_corrupt() {
    let mut m = load();
    for _ in 0..2000 {
        let mut rows = RowsBuilder::new();
        rows.push(1, &f32s(&[100.0])).unwrap();
        let out = m.run_system(1, 0.001, &rows.finish()).unwrap();
        assert!(out.commands.is_empty());
    }
}

/// The committed scene and the module description agree: every dynamic
/// component in `scenes/main.scene` is declared by the compiled module.
#[test]
fn project_scene_loads_against_module_description() {
    use bevy_ecs::prelude::World;
    use ymer_scene::{DynamicComponent, DynamicValue, Scene, TypeRegistry, register_builtin_types};

    let m = load();
    let mut reg = TypeRegistry::new();
    register_builtin_types(&mut reg);
    for c in &m.description().components {
        reg.register_dynamic_json(&serde_json::to_value(c).unwrap())
            .unwrap();
    }
    let root = repo_root().join("examples/sandbox");
    let scene = Scene::load(root.join("scenes/main.scene")).unwrap();
    let mut world = World::new();
    let map = scene.spawn_into(&mut world, &reg).unwrap();
    assert_eq!(map.len(), 4);

    let moving = world.get::<DynamicComponent>(map[&2]).unwrap();
    let life = moving.get("Lifetime").unwrap().get("seconds");
    assert_eq!(life, Some(&DynamicValue::F32(3.0)));
    assert!(moving.get("Position").is_some() && moving.get("Velocity").is_some());

    let project = std::fs::read_to_string(root.join("project.ymer")).unwrap();
    assert!(
        project.contains("start_scene: \"scenes/main.scene\""),
        "{project}"
    );
}

#[test]
fn sync_transform_copies_position_into_the_engine_transform() {
    let mut m = load();
    let d = m.description().clone();
    let sys = d.system(2).unwrap();
    // Columns: Position (12 bytes), then the engine Transform (40 bytes).
    assert_eq!(d.row_size(sys).unwrap(), 4 + 12 + 40);
    let mut rows = RowsBuilder::new();
    let mut payload = f32s(&[1.0, 2.0, 3.0]);
    payload.extend(f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 5.0, 5.0, 5.0]));
    rows.push(4, &payload).unwrap();
    let out = m.run_system(2, 0.016, &rows.finish()).unwrap();
    let parsed = parse_rows(&out.rows, 52).unwrap();
    let got = read_f32s(parsed[0].1);
    assert_eq!(got[..3], [1.0, 2.0, 3.0]); // Position unchanged
    assert_eq!(got[3..6], [1.0, 2.0, 3.0]); // translation
    assert_eq!(got[6..], [0.0, 0.0, 0.0, 1.0, 5.0, 5.0, 5.0]); // rotation, scale untouched
}

fn hud(m: &mut GameModule, clicked: &[String]) -> serde_json::Value {
    let input = ymer_script::encode_ui_input(&ymer_script::UiInput {
        viewport: [800.0, 600.0],
        scale: 1.0,
        clicked,
        ..Default::default()
    });
    let out = m
        .run_ui(0.016, &input)
        .unwrap()
        .expect("sandbox exports ymer_ui");
    serde_json::from_slice(&out).unwrap()
}

fn texts(v: &serde_json::Value, out: &mut Vec<String>) {
    if let Some(t) = v["text"].as_str() {
        out.push(t.to_string());
    }
    for c in v["children"]
        .as_array()
        .into_iter()
        .chain(v["nodes"].as_array())
        .flatten()
    {
        texts(c, out);
    }
}

#[test]
fn hud_has_a_clock_a_bar_and_a_reset_button() {
    let mut m = load();
    assert!(m.has_ui());
    let v = hud(&mut m, &[]);
    assert_eq!(v["version"], 1);
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["id"], "clock");
    assert_eq!(nodes[0]["text"], "time 0.0 s");
    let mut all = Vec::new();
    texts(&v, &mut all);
    assert!(
        all.contains(&"Reset".to_string()) && all.contains(&"resets 0".to_string()),
        "{all:?}"
    );
}

#[test]
fn clicking_reset_counts_and_restarts_lifetimes() {
    let mut m = load();
    let v = hud(&mut m, &["reset".to_string()]);
    let mut all = Vec::new();
    texts(&v, &mut all);
    assert!(all.contains(&"resets 1".to_string()), "{all:?}");
    // The next lifetime run restarts the timers instead of counting down.
    let mut rows = RowsBuilder::new();
    rows.push(3, &f32s(&[0.5])).unwrap();
    let out = m.run_system(1, 0.1, &rows.finish()).unwrap();
    assert_eq!(read_f32s(parse_rows(&out.rows, 4).unwrap()[0].1), [3.0]);
    assert!(out.commands.is_empty());
    // The flag is consumed: the following run counts down again.
    let mut rows = RowsBuilder::new();
    rows.push(3, &f32s(&[3.0])).unwrap();
    let out = m.run_system(1, 0.5, &rows.finish()).unwrap();
    assert_eq!(read_f32s(parse_rows(&out.rows, 4).unwrap()[0].1), [2.5]);
}
