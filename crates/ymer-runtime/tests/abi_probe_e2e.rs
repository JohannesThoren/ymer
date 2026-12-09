//! End-to-end for E-6 to E-9: `tests/fixtures/abi_probe`, compiled by rustc to real wasm32
//! with the guest helpers, run by `GameRuntime`. Proves that the guest and the runtime agree
//! on several queries, filters and markers, spawn handles (`ymer_spawned`), `Parent` and
//! `entity` fields, also across `save_scene`/`load_scene`; and the network imports (E-11,
//! E-12) over `LoopbackNet`.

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

fn abi_slots(rt: &mut GameRuntime) -> Vec<i32> {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q
        .iter(rt.world())
        .find(|dc| dc.get("Abi").is_some())
        .expect("the Abi entity");
    match dc.get("Abi").unwrap().get("v") {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn new_host_imports_work_in_real_wasm() {
    use ymer_core::{Camera, GlobalTransform, Input, Screen, Transform, Vec2};
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "probe", module: "game.wasm", start_scene: "main.scene")"#.to_vec(),
    );
    files.insert("main.scene".to_string(), b"(entities: [])".to_vec());
    files.insert(
        "prefab.scene".to_string(),
        br#"(entities: [(id: 0, components: {}, dynamic: {"Hp": {"v": 7.0}})])"#.to_vec(),
    );
    files.insert("game.wasm".to_string(), probe_wasm());
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).unwrap();
    let mut args = ymer_runtime::launch::LaunchArgs::default();
    args.set("level", "forest-2").unwrap();
    rt.set_launch_args(args);
    rt.world_mut().insert_resource(Screen {
        size: Vec2::new(200.0, 100.0),
    });
    rt.world_mut().spawn((
        Transform::from_xyz(0.0, 0.0, 10.0),
        GlobalTransform::default(),
        Camera::orthographic_2d(10.0),
    ));

    rt.step(0.1).unwrap(); // the Abi entity is spawned
    {
        let mut input = rt.world_mut().resource_mut::<Input>();
        input.push_text("åb");
        input.press("F5");
        input.add_wheel(Vec2::new(0.0, -2.0));
    }
    rt.step(0.1).unwrap();
    let logs: Vec<String> = rt
        .world()
        .resource::<ymer_core::ConsoleLog>()
        .entries()
        .map(|e| e.message.clone())
        .collect();
    assert!(logs.is_empty(), "{logs:?}");
    let v = abi_slots(&mut rt);
    assert_eq!(v[0], 8, "launch_arg");
    assert_eq!(v[1], 1, "platform");
    assert_eq!(v[2], 3, "text_input");
    assert_eq!(v[3], 500, "screen_to_world x = 5");
    assert!(v[4] > 0 && v[4] != -1, "scene_spawn id {}", v[4]);
    assert_eq!(v[5], "main.scene".len() as i32, "scene_current");
    assert_eq!(v[6], 1, "key_pressed(F5)");
    assert_eq!(v[7], -20, "mouse_wheel");
    assert!(hps(&mut rt).contains(&7.0), "the prefab was spawned");
}

fn net_slots(rt: &mut GameRuntime) -> Vec<i32> {
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let dc = q
        .iter(rt.world())
        .find(|dc| dc.get("Net").is_some())
        .expect("the Net entity");
    match dc.get("Net").unwrap().get("v") {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn frames_and_an_http_round_trip_over_the_loopback_in_real_wasm() {
    use ymer_runtime::net::{HttpResponse, LoopbackNet};
    const WS: &str = "ws://relay.test/room";
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "probe", module: "game.wasm", start_scene: "main.scene", net: ["ws", "http"])"#.to_vec(),
    );
    files.insert("main.scene".to_string(), b"(entities: [])".to_vec());
    files.insert("game.wasm".to_string(), probe_wasm());
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).unwrap();
    let net = LoopbackNet::new();
    net.listen(WS);
    net.serve_http(|req| {
        let probe = req.headers.iter().any(|(n, v)| n == "X-Probe" && v == "1");
        let mut body = format!("{} {} probe={probe} ", req.method, req.url).into_bytes();
        body.extend_from_slice(&req.body);
        Ok(HttpResponse { status: 201, body })
    });
    rt.set_net_backend(Box::new(net.clone()));
    let mut args = ymer_runtime::launch::LaunchArgs::default();
    args.set("net_url", WS).unwrap();
    args.set("http_url", "http://api.test/score").unwrap();
    rt.set_launch_args(args);

    rt.step(0.1).unwrap(); // the Net entity is spawned
    rt.step(0.1).unwrap(); // connect and http_start; the end-of-frame pump opens and answers
    let v = net_slots(&mut rt);
    assert_eq!((v[0], v[4]), (1, 1), "handle and request id");
    rt.step(0.1).unwrap(); // open: "ping" is sent; the response is read
    let peer = net.accept(WS).expect("the module connected");
    assert_eq!(peer.recv().as_deref(), Some(&b"ping"[..]));
    peer.send(b"pong");
    rt.step(0.1).unwrap(); // "pong" arrives and is echoed
    assert_eq!(peer.recv().as_deref(), Some(&b"echo:pong"[..]));

    let v = net_slots(&mut rt);
    assert_eq!(v[1], 1, "open");
    assert_eq!((v[2], v[3]), (1, 4), "one frame of 4 bytes received");
    let expected = "POST http://api.test/score probe=true hello".len() as i32;
    assert_eq!((v[5], v[6]), (201, expected), "HTTP status and body length");
    assert_eq!(v[7], 0, "no failed sends");
    let logs: Vec<String> = rt
        .world()
        .resource::<ymer_core::ConsoleLog>()
        .entries()
        .map(|e| e.message.clone())
        .collect();
    assert!(logs.is_empty(), "{logs:?}");
}

#[test]
fn the_mod_list_digest_and_choice_work_in_real_wasm() {
    use ymer_runtime::mods::{ModInfo, mods_digest};
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "probe", module: "game.wasm", start_scene: "main.scene")"#.to_vec(),
    );
    files.insert("main.scene".to_string(), b"(entities: [])".to_vec());
    files.insert("game.wasm".to_string(), probe_wasm());
    let pack = |id: &str| {
        ymer_mod::ModPack::from_files(vec![(
            "mod.json".to_string(),
            format!(r#"{{"id":"{id}","version":"1","api":1,"name":"{id}"}}"#).into_bytes(),
        )])
        .unwrap()
    };
    let (a, b) = (pack("a"), pack("b"));
    let mut rt =
        GameRuntime::load_with_mods(Arc::new(MemSource(files)), &[b.clone(), a.clone()]).unwrap();
    // The runner's list: b is off (found in mods/ but not loaded).
    rt.set_mod_catalog(vec![ModInfo::of(&a, true), ModInfo::of(&b, false)]);
    let (_, digest) = mods_digest(&rt.mod_catalog());

    rt.step(0.1).unwrap(); // the Mods entity is spawned
    rt.step(0.1).unwrap();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let v = match q
        .iter(rt.world())
        .find_map(|dc| dc.get("Mods"))
        .and_then(|c| c.get("v"))
    {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(v[0], 2, "both mods are listed");
    assert_eq!(v[1], 1, "only a is active");
    assert_eq!(v[2], i32::from(digest[0]));
    assert_eq!(v[3], i32::from(b.digest()[0]));
    assert_eq!(v[4], 0, "the choice is stored");
    let b_now = rt.mod_catalog().into_iter().find(|m| m.id == "b").unwrap();
    assert!(!b_now.enabled);
}

#[test]
fn collision_queries_work_in_real_wasm() {
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "probe", module: "game.wasm", start_scene: "main.scene")"#.to_vec(),
    );
    files.insert("main.scene".to_string(), b"(entities: [])".to_vec());
    files.insert("game.wasm".to_string(), probe_wasm());
    let mut rt = GameRuntime::load(Arc::new(MemSource(files))).unwrap();
    rt.step(0.1).unwrap(); // the wall and the Phys entity are spawned
    rt.step(0.1).unwrap(); // this frame's snapshot holds the wall
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    let v = match q
        .iter(rt.world())
        .find_map(|dc| dc.get("Phys"))
        .and_then(|c| c.get("v"))
    {
        Some(DynamicValue::I32s(v)) => v.clone(),
        other => panic!("{other:?}"),
    };
    let mut walls = rt
        .world_mut()
        .query_filtered::<Entity, With<ymer_core::Collider>>();
    let wall = walls.single(rt.world()).unwrap();
    let wall_id = rt.entity_id(wall) as i32;
    assert_eq!((v[0], v[1]), (1, wall_id), "overlap");
    assert_eq!(
        (v[2], v[3]),
        (wall_id, 900),
        "raycast to the wall's face at x = 9"
    );
    assert_eq!(
        (v[4], v[5]),
        (850, ymer_script::CONTACT_RIGHT as i32),
        "move_aabb stops flush"
    );
}
