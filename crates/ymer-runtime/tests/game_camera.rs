//! E-3: `Camera` as engine component 3: a column a module can read and write (zoom, switch
//! projection, priority), a spawn component, and `priority` picks the camera that is drawn.
//! WAT guests; no GPU (`render_image`).

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::{AssetSource, Camera, Transform};
use ymer_runtime::game_runtime::GameRuntime;

#[derive(Default)]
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

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A guest with one system `sys`; `body` runs per row with `$a` at the row's first column
/// (after the id). `cmds` is a command blob (count first) written after the rows.
fn guest(sys: &str, body: &str, cmds: &[u8]) -> Vec<u8> {
    guest_json(
        format!(r#"{{"components":[],"systems":[{sys}]}}"#),
        body,
        cmds,
    )
}

/// As `guest`, for a module built after E-34 (`"engine_revision":1`: Camera is 32 bytes).
fn guest_e34(sys: &str, body: &str, cmds: &[u8]) -> Vec<u8> {
    guest_json(
        format!(r#"{{"components":[],"systems":[{sys}],"engine_revision":1}}"#),
        body,
        cmds,
    )
}

fn guest_json(json: String, body: &str, cmds: &[u8]) -> Vec<u8> {
    let tail = if cmds.is_empty() {
        "(i32.store (i32.add (local.get $out) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))"
            .to_string()
    } else {
        format!(
            "(memory.copy (i32.add (local.get $out) (local.get $len)) (i32.const 2048) (i32.const {n}))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $out)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const {n}))))",
            n = cmds.len()
        )
    };
    format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{json_esc}")
  (data (i32.const 2048) "{cmds_esc}")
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
    (local $out i32) (local $i i32) (local $n i32) (local $a i32) (local $stride i32)
    (local.set $out (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (i32.add (local.get $len) (i32.const 1024))))
    (memory.copy (local.get $out) (local.get $ptr) (local.get $len))
    (local.set $n (i32.load (local.get $out)))
    (if (i32.gt_u (local.get $n) (i32.const 0))
      (then (local.set $stride (i32.div_u (i32.sub (local.get $len) (i32.const 4)) (local.get $n)))))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $a (i32.add (local.get $out)
           (i32.add (i32.const 8) (i32.mul (local.get $i) (local.get $stride)))))
        {body}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    {tail}))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
        cmds_esc = esc(cmds),
    )
    .into_bytes()
}

const T0: &str =
    "(translation: (0.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";
const T_FAR: &str =
    "(translation: (100.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))";
const SPRITE: &str = r#""Sprite": (size: (4.0, 4.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0)),
    "Transform": (translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))"#;

/// Camera 1 looks at a white sprite at the origin; camera 2 (priority `p2`) looks at nothing.
fn two_cameras(p2: i32) -> String {
    format!(
        r#"(entities: [
  (id: 1, components: {{"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 10.0), "Transform": {T0}}}),
  (id: 2, components: {{"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 10.0, priority: {p2}), "Transform": {T_FAR}}}),
  (id: 3, components: {{{SPRITE}}}),
])"#
    )
}

fn runtime(scene: &str, wasm: Vec<u8>) -> GameRuntime {
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Cam", module: "game.wasm", start_scene: "s.scene",
            clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0))"#
            .to_vec(),
    );
    files.insert("s.scene".to_string(), scene.as_bytes().to_vec());
    files.insert("game.wasm".to_string(), wasm);
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

fn idle() -> Vec<u8> {
    guest(r#"{"id":0,"name":"idle","reads":[],"writes":[]}"#, "", &[])
}

fn cameras(rt: &mut GameRuntime) -> Vec<(Camera, f32)> {
    let mut q = rt.world_mut().query::<(&Camera, &Transform)>();
    let mut v: Vec<(Camera, f32)> = q
        .iter(rt.world())
        .map(|(c, t)| (*c, t.translation.x))
        .collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v
}

/// Is the sprite at the origin in the middle of the picture?
fn sees_sprite(rt: &mut GameRuntime) -> bool {
    rt.render_image(40, 40).get_pixel(20, 20).0 != [0, 0, 0, 255]
}

// Camera layout: orthographic 0, ortho_height 4, fov_y_radians 8, z_near 12, z_far 16,
// priority 20; 24 bytes.

#[test]
fn a_module_can_zoom_and_switch_projection_through_the_camera_column() {
    let body = "(f32.store (i32.add (local.get $a) (i32.const 4))
                  (f32.add (f32.load (i32.add (local.get $a) (i32.const 4))) (f32.const 1.5)))
                (i32.store (local.get $a) (i32.const 0))
                (f32.store (i32.add (local.get $a) (i32.const 8)) (f32.const 0.5))";
    let wasm = guest(
        r#"{"id":0,"name":"zoom","reads":["Camera"],"writes":["Camera"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(&two_cameras(0), wasm);
    rt.step(0.016).unwrap();
    for (cam, _) in cameras(&mut rt) {
        assert_eq!(cam.ortho_height, 11.5);
        assert!(!cam.orthographic);
        assert_eq!(cam.fov_y_radians, 0.5);
        assert_eq!(
            (cam.z_near, cam.z_far),
            (0.1, 100.0),
            "untouched fields keep their values"
        );
    }
}

#[test]
fn a_read_only_camera_column_is_not_written_back() {
    let wasm = guest(
        r#"{"id":0,"name":"peek","reads":["Camera"],"writes":[]}"#,
        "(f32.store (i32.add (local.get $a) (i32.const 4)) (f32.const 99.0))",
        &[],
    );
    let mut rt = runtime(&two_cameras(0), wasm);
    rt.step(0.016).unwrap();
    assert!(cameras(&mut rt).iter().all(|(c, _)| c.ortho_height == 10.0));
}

#[test]
fn moving_the_camera_by_its_transform_changes_what_is_drawn() {
    // Only camera 1 (priority 0, the first) is drawn; a module moves it away from the sprite.
    let scene = format!(
        r#"(entities: [
  (id: 1, components: {{"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 10.0), "Transform": {T0}}}),
  (id: 3, components: {{{SPRITE}}}),
])"#
    );
    let mut rt = runtime(&scene, idle());
    rt.step(0.016).unwrap();
    assert!(sees_sprite(&mut rt));
    let wasm = guest(
        r#"{"id":0,"name":"pan","reads":["Camera"],"writes":["Transform"]}"#,
        // Columns: Camera (24 bytes), then Transform; translation.x at 24.
        "(f32.store (i32.add (local.get $a) (i32.const 24)) (f32.const 50.0))",
        &[],
    );
    let mut rt = runtime(&scene, wasm);
    rt.step(0.016).unwrap();
    assert!(!sees_sprite(&mut rt));
}

#[test]
fn the_camera_with_the_highest_priority_is_drawn() {
    let mut rt = runtime(&two_cameras(0), idle());
    rt.step(0.016).unwrap();
    assert!(
        sees_sprite(&mut rt),
        "equal priority: the first camera, as before"
    );
    let mut rt = runtime(&two_cameras(1), idle());
    rt.step(0.016).unwrap();
    assert!(!sees_sprite(&mut rt), "camera 2 has priority 1");
    let mut rt = runtime(&two_cameras(-1), idle());
    rt.step(0.016).unwrap();
    assert!(sees_sprite(&mut rt), "negative priority loses");
}

#[test]
fn a_module_switches_cameras_by_writing_priority() {
    // Raise the priority of the camera at x = 100 (the only one with x > 50).
    let body = "(if (f32.gt (f32.load (i32.add (local.get $a) (i32.const 24))) (f32.const 50.0))
                  (then (i32.store (i32.add (local.get $a) (i32.const 20)) (i32.const 5))))";
    let wasm = guest(
        r#"{"id":0,"name":"switch","reads":["Camera","Transform"],"writes":["Camera"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(&two_cameras(0), wasm);
    assert!(sees_sprite(&mut rt));
    rt.step(0.016).unwrap();
    let prios: Vec<i32> = cameras(&mut rt).iter().map(|(c, _)| c.priority).collect();
    assert_eq!(prios, [0, 5]);
    assert!(!sees_sprite(&mut rt));
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn a_spawn_command_can_create_a_camera() {
    let mut cmds = Vec::new();
    cmds.extend(1u32.to_le_bytes()); // command_count
    cmds.extend(2u32.to_le_bytes()); // spawn
    cmds.extend(2u32.to_le_bytes()); // two components
    cmds.extend(0x8000_0003u32.to_le_bytes()); // Camera
    cmds.extend(1u32.to_le_bytes()); // orthographic
    cmds.extend(f32s(&[6.0, 0.8, 0.5, 50.0])); // ortho_height, fov, near, far
    cmds.extend(7i32.to_le_bytes()); // priority
    cmds.extend(0x8000_0000u32.to_le_bytes()); // Transform
    cmds.extend(f32s(&[100.0, 0.0, 10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]));
    let wasm = guest(r#"{"id":0,"name":"sp","reads":[],"writes":[]}"#, "", &cmds);
    let scene = format!("(entities: [(id: 3, components: {{{SPRITE}}})])");
    let mut rt = runtime(&scene, wasm);
    assert_eq!(cameras(&mut rt).len(), 0);
    rt.step(0.016).unwrap();
    let cams = cameras(&mut rt);
    assert_eq!(cams.len(), 1);
    let (c, x) = cams[0];
    assert!(c.orthographic);
    assert_eq!(
        (
            c.ortho_height,
            c.fov_y_radians,
            c.z_near,
            c.z_far,
            c.priority
        ),
        (6.0, 0.8, 0.5, 50.0, 7)
    );
    assert_eq!(x, 100.0);
}

#[test]
fn camera_priority_is_stored_in_scenes_and_defaults_to_zero() {
    let mut rt = runtime(&two_cameras(3), idle());
    let prios: Vec<i32> = cameras(&mut rt).iter().map(|(c, _)| c.priority).collect();
    assert_eq!(prios, [0, 3]);
    let saved = rt.save_scene();
    rt.load_scene(saved).unwrap();
    let prios: Vec<i32> = cameras(&mut rt).iter().map(|(c, _)| c.priority).collect();
    assert_eq!(prios, [0, 3]);
}

// ------------------------------------------------------------------ E-34

/// One orthographic camera with the pixel mode on (16 px per unit, fit mode).
const PIXEL_CAMERA: &str = r#"(entities: [
  (id: 1, components: {"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true, ortho_height: 10.0, pixels_per_unit: 16, scale_mode: 1),
    "Transform": (translation: (0.0, 0.0, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))}),
])"#;

#[test]
fn a_module_from_before_e34_still_sees_a_24_byte_camera_and_keeps_the_pixel_fields() {
    // Columns: Camera (24 bytes), then Transform; translation.x at 24. Writes ortho_height
    // and pans: with a 32-byte Camera it would write into the pixel fields instead.
    let body = "(f32.store (i32.add (local.get $a) (i32.const 4)) (f32.const 12.0))
                (f32.store (i32.add (local.get $a) (i32.const 24)) (f32.const 3.0))";
    let wasm = guest(
        r#"{"id":0,"name":"old","reads":["Camera"],"writes":["Camera","Transform"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(PIXEL_CAMERA, wasm);
    rt.step(0.016).unwrap();
    let (c, x) = cameras(&mut rt)[0];
    assert_eq!(c.ortho_height, 12.0);
    assert_eq!(x, 3.0);
    assert_eq!(
        (c.pixels_per_unit, c.scale_mode),
        (16, 1),
        "kept from the scene"
    );
}

#[test]
fn a_module_built_after_e34_reads_and_writes_the_pixel_fields() {
    // Camera is 32 bytes: pixels_per_unit at 24, scale_mode at 28; Transform at 32.
    let body = "(if (i32.eq (i32.load (i32.add (local.get $a) (i32.const 24))) (i32.const 16))
                  (then (i32.store (i32.add (local.get $a) (i32.const 24)) (i32.const 64))))
                (i32.store (i32.add (local.get $a) (i32.const 28))
                  (i32.sub (i32.const 1) (i32.load (i32.add (local.get $a) (i32.const 28)))))
                (f32.store (i32.add (local.get $a) (i32.const 32)) (f32.const 5.0))";
    let wasm = guest_e34(
        r#"{"id":0,"name":"new","reads":["Camera"],"writes":["Camera","Transform"]}"#,
        body,
        &[],
    );
    let mut rt = runtime(PIXEL_CAMERA, wasm);
    rt.step(0.016).unwrap();
    let (c, x) = cameras(&mut rt)[0];
    assert_eq!((c.pixels_per_unit, c.scale_mode), (64, 0));
    assert_eq!((c.ortho_height, x), (10.0, 5.0));
}

#[test]
fn a_spawned_camera_carries_the_pixel_fields_after_e34_and_defaults_them_before() {
    let spawn = |pixels: bool| {
        let mut cmds = Vec::new();
        cmds.extend(1u32.to_le_bytes());
        cmds.extend(2u32.to_le_bytes());
        cmds.extend(2u32.to_le_bytes()); // Transform (cameras() reads it) and Camera
        cmds.extend(0x8000_0000u32.to_le_bytes());
        cmds.extend(f32s(&[0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]));
        cmds.extend(0x8000_0003u32.to_le_bytes());
        cmds.extend(1u32.to_le_bytes());
        cmds.extend(f32s(&[11.25, 0.8, 0.5, 50.0]));
        cmds.extend(0i32.to_le_bytes());
        if pixels {
            cmds.extend(64u32.to_le_bytes());
            cmds.extend(1u32.to_le_bytes());
        }
        cmds
    };
    let sys = r#"{"id":0,"name":"sp","reads":[],"writes":[]}"#;
    let scene = "(entities: [])";
    let mut rt = runtime(scene, guest_e34(sys, "", &spawn(true)));
    rt.step(0.016).unwrap();
    let c = cameras(&mut rt)[0].0;
    assert_eq!(
        (c.ortho_height, c.pixels_per_unit, c.scale_mode),
        (11.25, 64, 1)
    );
    let mut rt = runtime(scene, guest(sys, "", &spawn(false)));
    rt.step(0.016).unwrap();
    let c = cameras(&mut rt)[0].0;
    assert_eq!(
        (c.ortho_height, c.pixels_per_unit, c.scale_mode),
        (11.25, 0, 0)
    );
}

#[test]
fn the_pixel_fields_are_stored_in_scenes_and_default_to_off() {
    let mut rt = runtime(PIXEL_CAMERA, idle());
    let saved = rt.save_scene();
    rt.load_scene(saved).unwrap();
    let c = cameras(&mut rt)[0].0;
    assert_eq!((c.pixels_per_unit, c.scale_mode), (16, 1));
    let mut rt = runtime(&two_cameras(0), idle());
    assert!(
        cameras(&mut rt)
            .iter()
            .all(|(c, _)| (c.pixels_per_unit, c.scale_mode) == (0, 0))
    );
}
