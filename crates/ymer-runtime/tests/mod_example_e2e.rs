//! End-to-end with real wasm: the sandbox game module plus the example mod `examples/bob-mod`
//! (built by rustc for wasm32), run headlessly. Needs the wasm32 toolchain, so it is
//! ignored by default:
//!
//! `cargo test -p ymer-runtime --test mod_example_e2e -- --ignored`

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_mod::ModPack;
use ymer_runtime::game_runtime::{GameRuntime, ModState};
use ymer_scene::{DynamicComponent, DynamicValue};

struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect()
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Builds `examples/<dir>` for wasm32 and returns the `.wasm` bytes.
fn build(dir: &str, artifact: &str) -> Vec<u8> {
    let target = std::env::var_os("SANDBOX_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/sandbox-target-mod"));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Process::new(cargo)
        .args([
            "build",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--manifest-path",
        ])
        .arg(repo_root().join("examples").join(dir).join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .expect("could not start cargo");
    assert!(
        out.status.success(),
        "building {dir} failed (is the wasm32-unknown-unknown target installed?):\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read(target.join(format!("wasm32-unknown-unknown/release/{artifact}.wasm"))).unwrap()
}

fn positions(rt: &mut GameRuntime) -> Vec<[f32; 3]> {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    q.iter(rt.world())
        .filter_map(|dc| match dc.get("Position")?.get("pos")? {
            DynamicValue::F32s(p) => Some([p[0], p[1], p[2]]),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs the wasm32-unknown-unknown toolchain; builds examples/sandbox and examples/bob-mod"]
fn the_bob_mod_makes_the_sandbox_position_oscillate() {
    let game_wasm = build("sandbox", "sandbox");
    let bob_wasm = build("bob-mod", "bob_mod");

    let scene = r#"(entities: [
      (id: 0, components: {}, dynamic: {
        "Position": {"pos": [1.0, 5.0, 0.0]},
        "bob/Bob": {"amplitude": 2.0, "speed": 3.0, "phase": 0.0}}),
      (id: 1, components: {}, dynamic: {"Position": {"pos": [9.0, 9.0, 9.0]}}),
    ])"#;
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "sandbox", module: "game.wasm", start_scene: "main.scene")"#
            .to_vec(),
    );
    files.insert("main.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), game_wasm);

    let mod_json = std::fs::read(repo_root().join("examples/bob-mod/mod.json")).unwrap();
    let pack = ModPack::from_files(vec![
        ("mod.json".to_string(), mod_json),
        ("bob.wasm".to_string(), bob_wasm),
    ])
    .unwrap();
    pack.check_compat("sandbox", "0.1.0").unwrap();

    let mut rt = GameRuntime::load_with_mods(Arc::new(MemSource(files)), &[pack]).unwrap();
    assert_eq!(
        rt.mod_status()[0].state,
        ModState::Loaded,
        "{:?}",
        rt.mod_status()
    );

    let mut seen_up = false;
    let mut seen_down = false;
    for frame in 1..=40 {
        rt.step(0.1).unwrap();
        let pos = positions(&mut rt);
        assert_eq!(pos.len(), 2);
        // The entity without Bob never moves.
        assert!(pos.contains(&[9.0, 9.0, 9.0]), "frame {frame}: {pos:?}");
        let bobbing = pos.iter().find(|p| p[0] == 1.0).expect("bobbing entity");
        let want = 5.0 + 2.0 * (3.0 * 0.1 * frame as f32).sin();
        assert!(
            (bobbing[1] - want).abs() < 1e-3,
            "frame {frame}: {} vs {want}",
            bobbing[1]
        );
        seen_up |= bobbing[1] > 6.5;
        seen_down |= bobbing[1] < 3.5;
    }
    assert!(seen_up && seen_down, "it oscillates around its base");
}
