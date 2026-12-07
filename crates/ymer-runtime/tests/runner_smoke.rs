//! The runner path without a window: a game directory on disk, a mod in `mods/` next to the
//! "executable" that shadows a scene file, `resolve_source` + `apply_mods` + `GameRuntime::load`,
//! 120 frames, and the world values at the end. The same code the `ymer-runner` binary runs
//! before it opens a window; the window itself cannot be exercised headlessly.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ymer_mod::ModPack;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::runner::{apply_mods, open_storage, resolve_source};
use ymer_scene::{DynamicComponent, DynamicValue};

const GAME_RON: &str = r#"GameManifest(
    format: 1,
    name: "Smoke",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
)"#;

const BASE_SCENE: &str = r#"(entities: [
  (id: 0, components: {}, dynamic: {"Counter": {"v": 1.0}}),
])"#;

const MOD_SCENE: &str = r#"(entities: [
  (id: 0, components: {}, dynamic: {"Counter": {"v": 100.0}}),
  (id: 1, components: {}, dynamic: {"Counter": {"v": 200.0}}),
])"#;

const DESC: &str = r#"{"components":[
 {"name":"Counter","fields":[{"name":"v","type":"f32"}],"default":{"v":0.0}}],
 "systems":[{"id":0,"name":"inc","reads":["Counter"],"writes":["Counter"]}]}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// Adds `dt` to every `Counter.v` (rows are 8 bytes after a `u32` count).
fn inc_module() -> Vec<u8> {
    let json = DESC.replace('\n', "");
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (local $i i32) (local $n i32) (local $a i32)
    (local.set $n (i32.load (local.get $ptr)))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $ptr) (i32.add (i32.const 8) (i32.mul (local.get $i) (i32.const 8)))))
        (f32.store (local.get $a) (f32.add (f32.load (local.get $a)) (local.get $dt)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn write_game(dir: &Path) {
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(dir.join("game.ron"), GAME_RON).unwrap();
    std::fs::write(dir.join("game.wasm"), inc_module()).unwrap();
    std::fs::write(dir.join("scenes/main.scene"), BASE_SCENE).unwrap();
}

fn write_scene_mod(exe: &Path) {
    let pack = ModPack::from_files(vec![
        (
            "mod.json".to_string(),
            br#"{"id":"more","name":"More","version":"1.0.0","api":1,"game":"Smoke"}"#.to_vec(),
        ),
        (
            "scenes/main.scene".to_string(),
            MOD_SCENE.as_bytes().to_vec(),
        ),
    ])
    .unwrap();
    std::fs::create_dir_all(exe.join("mods")).unwrap();
    pack.to_pak_file(&exe.join("mods/more.pak")).unwrap();
}

fn counters(rt: &mut GameRuntime) -> Vec<f32> {
    let mut out = Vec::new();
    let mut q = rt.world_mut().query::<&DynamicComponent>();
    for dc in q.iter(rt.world()) {
        if let Some(DynamicValue::F32(v)) = dc.get("Counter").and_then(|f| f.get("v")) {
            out.push(*v);
        }
    }
    out.sort_by(f32::total_cmp);
    out
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn directory_game_with_a_scene_mod_runs_120_frames() {
    let game = tempfile::tempdir().unwrap();
    let exe = tempfile::tempdir().unwrap();
    write_game(game.path());
    write_scene_mod(exe.path());

    let (base, _label) = resolve_source(Some(game.path()), exe.path()).unwrap();
    let (source, mods) = apply_mods(base, exe.path(), false).unwrap();
    assert_eq!(mods, ["more"]);

    let mut rt = GameRuntime::load(source).unwrap();
    rt.set_storage(open_storage(exe.path(), &rt.manifest().name.clone()));
    assert_eq!(rt.manifest().name, "Smoke");
    // The mod's scene replaced the game's: two counters, not one.
    assert_eq!(counters(&mut rt), [100.0, 200.0]);
    for _ in 0..120 {
        rt.step(1.0 / 60.0).unwrap();
    }
    let c = counters(&mut rt);
    assert!(near(c[0], 102.0) && near(c[1], 202.0), "{c:?}");
}

#[test]
fn no_mods_flag_runs_the_game_as_shipped() {
    let game = tempfile::tempdir().unwrap();
    let exe = tempfile::tempdir().unwrap();
    write_game(game.path());
    write_scene_mod(exe.path());

    let (base, _) = resolve_source(Some(game.path()), exe.path()).unwrap();
    let (source, mods) = apply_mods(base, exe.path(), true).unwrap();
    assert!(mods.is_empty());
    let mut rt = GameRuntime::load(source).unwrap();
    for _ in 0..120 {
        rt.step(1.0 / 60.0).unwrap();
    }
    let c = counters(&mut rt);
    assert_eq!(c.len(), 1);
    assert!(near(c[0], 3.0), "{c:?}");
}

#[test]
fn a_game_pak_next_to_the_exe_is_found_and_runs() {
    let exe = tempfile::tempdir().unwrap();
    let mut w = ymer_pak::PakWriter::new();
    w.add("game.ron", GAME_RON.as_bytes().to_vec());
    w.add("game.wasm", inc_module());
    w.add("scenes/main.scene", BASE_SCENE.as_bytes().to_vec());
    w.write(&exe.path().join("game.pak")).unwrap();

    let (base, label) = resolve_source(None, exe.path()).unwrap();
    assert!(label.contains("game.pak"), "{label}");
    let (source, _) = apply_mods(base, exe.path(), false).unwrap();
    let mut rt = GameRuntime::load(source).unwrap();
    rt.step(0.5).unwrap();
    assert_eq!(counters(&mut rt), [1.5]);
}

#[test]
fn storage_for_the_runner_lives_in_saves_next_to_the_exe() {
    let exe = tempfile::tempdir().unwrap();
    let mut s = open_storage(exe.path(), "Smoke");
    assert!(
        !exe.path().join("saves").exists(),
        "nothing is created before the first write"
    );
    s.write("slot", b"abc").unwrap();
    assert_eq!(
        std::fs::read(exe.path().join("saves/Smoke/slot")).unwrap(),
        b"abc"
    );
}

#[test]
fn textures_next_to_the_game_are_listed_through_the_mod_layer() {
    // `load_game_assets` itself needs a GPU adapter (an offscreen `Renderer`), which a headless
    // machine may not have; what it reads is `list("", ..)` of the source, checked here.
    let game = tempfile::tempdir().unwrap();
    let exe = tempfile::tempdir().unwrap();
    write_game(game.path());
    write_scene_mod(exe.path());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(game.path().join("red.png"))
        .unwrap();
    let (base, _) = resolve_source(Some(game.path()), exe.path()).unwrap();
    let (source, _) = apply_mods(base, exe.path(), false).unwrap();
    assert_eq!(source.list("", "png"), ["red.png"]);
    assert!(source.list("", "glb").is_empty());
}

fn run_binary(args: &[&std::ffi::OsStr], cwd: &Path) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ymer-runner"))
        .args(args)
        .current_dir(cwd)
        // No way to open a window: without these the child cannot connect to a display on Linux.
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start ymer-runner");
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(60) {
            child.kill().unwrap();
            panic!("ymer-runner did not exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn binary_prints_help_and_rejects_bad_paths_without_a_window() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, out, _) = run_binary(&["--help".as_ref()], tmp.path());
    assert_eq!(code, Some(0));
    assert!(out.contains("USAGE") && out.contains("--no-mods"), "{out}");

    let missing = tmp.path().join("nope.pak");
    let (code, _, err) = run_binary(&[missing.as_os_str()], tmp.path());
    assert_eq!(code, Some(1));
    assert!(err.contains("does not exist"), "{err}");

    let (code, _, err) = run_binary(&["a".as_ref(), "b".as_ref()], tmp.path());
    assert_eq!(code, Some(2));
    assert!(err.contains("too many arguments"), "{err}");
}

#[cfg(target_os = "linux")]
#[test]
fn binary_loads_a_game_and_fails_cleanly_when_there_is_no_display() {
    let game = tempfile::tempdir().unwrap();
    write_game(game.path());
    let (code, _, err) = run_binary(
        &[game.path().as_os_str(), "--no-mods".as_ref()],
        game.path(),
    );
    assert_eq!(code, Some(1), "{err}");
    // Loading got as far as the window: the game was read and its name logged.
    assert!(err.contains("game: Smoke"), "{err}");
    assert!(err.starts_with("") && err.contains("error:"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}
