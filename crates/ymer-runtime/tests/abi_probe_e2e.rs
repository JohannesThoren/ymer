//! End-to-end for E-6 to E-9: `tests/fixtures/abi_probe`, compiled by rustc to real wasm32
//! with the guest helpers, run by `GameRuntime`. Proves that the guest and the runtime agree
//! on several queries, filters and markers, spawn handles (`ymer_spawned`), `Parent` and
//! `entity` fields, also across `save_scene`/`load_scene`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use ymer_core::AssetSource;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_scene::{DynamicComponent, DynamicValue, Scene};

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, _prefix: &str, _extension: &str) -> Vec<String> {
        Vec::new()
    }
}

fn probe_wasm() -> Vec<u8> {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/abi_probe/Cargo.toml");
    let target = std::env::var_os("SANDBOX_TARGET_DIR")
        .map(|d| PathBuf::from(d).join("abi-probe"))
        .unwrap_or_else(|| PathBuf::from("/tmp/abi-probe-target"));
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
        "building abi_probe failed (is the wasm32-unknown-unknown target installed?):\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read(target.join("wasm32-unknown-unknown/release/abi_probe.wasm")).unwrap()
}

fn hp(world: &World, e: Entity) -> Option<f32> {
    match world.get::<DynamicComponent>(e)?.get("Hp")?.get("v")? {
        DynamicValue::F32(v) => Some(*v),
        _ => None,
    }
}

fn by_hp(rt: &mut GameRuntime, v: f32) -> Entity {
    let found: Vec<Entity> = rt.world_mut().query::<Entity>().iter(rt.world()).collect();
    found
        .into_iter()
        .find(|e| hp(rt.world(), *e) == Some(v))
        .unwrap_or_else(|| panic!("no entity with Hp {v}"))
}

fn hps(rt: &mut GameRuntime) -> Vec<f32> {
    let all: Vec<Entity> = rt.world_mut().query::<Entity>().iter(rt.world()).collect();
    let mut v: Vec<f32> = all.into_iter().filter_map(|e| hp(rt.world(), e)).collect();
    v.sort_by(f32::total_cmp);
    v
}

/// The child (Hp 30): its parent's and its link target's Hp.
fn child_links(rt: &mut GameRuntime) -> (Option<f32>, Option<f32>) {
    let child = by_hp(rt, 30.0);
    let w = rt.world();
    let parent = w.get::<ChildOf>(child).and_then(|c| hp(w, c.0));
    let target = match w
        .get::<DynamicComponent>(child)
        .unwrap()
        .get("Link")
        .unwrap()
        .get("target")
    {
        Some(DynamicValue::Entity(Some(t))) => hp(w, *t),
        other => panic!("{other:?}"),
    };
    (parent, target)
}

#[test]
fn queries_filters_spawn_handles_and_references_work_in_real_wasm() {
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "probe", module: "game.wasm", start_scene: "main.scene")"#.to_vec(),
    );
    files.insert("main.scene".to_string(), b"(entities: [])".to_vec());
    files.insert("game.wasm".to_string(), probe_wasm());
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).unwrap();

    // Frame 1: spawn (tokens 1, 2), link sees both ids and spawns the child under the
    // first; count: the alive entity gains 1 (Hp 20) + 101 (Hp 30, has a Parent).
    rt.step(0.1).unwrap();
    let logs: Vec<String> = rt
        .world()
        .resource::<ymer_core::ConsoleLog>()
        .entries()
        .map(|e| e.message.clone())
        .collect();
    assert!(logs.is_empty(), "{logs:?}");
    assert_eq!(hps(&mut rt), vec![20.0, 30.0, 112.0]);
    assert_eq!(child_links(&mut rt), (Some(112.0), Some(20.0)));

    // Through a saved and reloaded scene the parent link and the entity field are remapped.
    let saved = rt.save_scene().to_ron().unwrap();
    rt.load_scene(Scene::from_ron(&saved).unwrap()).unwrap();
    rt.step(0.1).unwrap();
    assert_eq!(hps(&mut rt), vec![20.0, 30.0, 214.0]);
    assert_eq!(child_links(&mut rt), (Some(214.0), Some(20.0)));

    // Despawning the parent from outside takes the child; the module keeps running.
    let parent = by_hp(&mut rt, 214.0);
    rt.world_mut().despawn(parent);
    rt.step(0.1).unwrap();
    assert_eq!(hps(&mut rt), vec![20.0]);
}
