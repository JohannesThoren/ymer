//! E-16 measurement: a 50 x 50 tile map (2 500 tiles) as one sprite entity per tile versus the
//! planned batch (one `TileLayer` that turns a grid of tile indices into draw items). Timed, so
//! it is `#[ignore]`d; run it on purpose and copy the numbers to the plan ledger:
//!
//! `cargo test -p ymer-runtime --test tile_measure -- --ignored --nocapture`
//!
//! What is timed, per frame, median of many runs (CPU; the GPU path is the same for both, see
//! the ledger):
//! - `propagate_transforms` (each tile entity has a `Transform` and `GlobalTransform`),
//! - `build_render_list` (query, per-sprite `uv_transform`, back-to-front sort of all sprites),
//! - the batch: the same 2 500 `DrawItem`s built from a `Vec<u32>` grid, no ECS, no sort,
//! - with every tile solid as a `Collider`: `GameRuntime::step` with an idle module (the frame's
//!   collision snapshot) and one `move_aabb` query.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy_ecs::prelude::*;
use ymer_core::{
    AssetSource, Camera, Collider, Color, GlobalTransform, Mat4, Sprite, Transform, Vec2, Vec3,
    propagate_transforms,
};
use ymer_render::{Assets, DrawItem};
use ymer_runtime::game_runtime::GameRuntime;

const W: u32 = 50;
const H: u32 = 50;
const RUNS: usize = 200;

fn median(mut f: impl FnMut()) -> Duration {
    for _ in 0..10 {
        f();
    }
    let mut times: Vec<Duration> = (0..RUNS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    times.sort();
    times[RUNS / 2]
}

fn tile_index(x: u32, y: u32) -> u32 {
    (x * 7 + y * 13) % 256
}

fn sprite(x: u32, y: u32) -> Sprite {
    Sprite {
        texture: "tiles.png".into(),
        size: Vec2::ONE,
        color: Color::WHITE,
        columns: 16,
        rows: 16,
        index: tile_index(x, y),
        flip_x: false,
        flip_y: false,
    }
}

fn tile_world(colliders: bool) -> World {
    let mut world = World::new();
    world.spawn((
        Transform::from_xyz(25.0, 25.0, 10.0),
        GlobalTransform::default(),
        Camera::orthographic_2d(30.0),
    ));
    for y in 0..H {
        for x in 0..W {
            let mut e = world.spawn((
                Transform::from_xyz(x as f32, y as f32, 0.0),
                GlobalTransform::default(),
                sprite(x, y),
            ));
            if colliders {
                e.insert(Collider::new(0.5, 0.5, 0.5));
            }
        }
    }
    propagate_transforms(&mut world);
    world
}

/// What a `TileLayer` would hand the renderer: one quad per cell from the grid.
fn batch(grid: &[u32], quad: ymer_core::MeshId, texture: ymer_core::TextureId) -> Vec<DrawItem> {
    let mut out = Vec::with_capacity(grid.len());
    let layer = Mat4::IDENTITY;
    let mut s = sprite(0, 0);
    for (i, &tile) in grid.iter().enumerate() {
        let (x, y) = ((i as u32 % W) as f32, (i as u32 / W) as f32);
        s.index = tile;
        out.push(DrawItem {
            mesh: quad,
            texture,
            transform: layer * Mat4::from_translation(Vec3::new(x, y, 0.0)),
            color: s.color,
            uv_transform: s.uv_transform(),
        });
    }
    out
}

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// A game whose module has one system that reads nothing (it is called with no rows).
fn idle_game() -> GameRuntime {
    let json = r#"{"components":[],"systems":[{"id":0,"name":"idle","reads":[],"writes":[]}]}"#;
    let esc: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
    let wasm = format!(
        r#"(module
  (memory (export "memory") 2)
  (global $heap (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{esc}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {len})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64)
    (global.set $heap (i32.const 4096))
    (i32.store (i32.add (local.get 2) (local.get 3)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get 2)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get 3) (i32.const 4))))))"#,
        len = json.len()
    );
    let mut files = HashMap::new();
    files.insert(
        "game.ron".into(),
        br#"GameManifest(format: 1, name: "Tiles", module: "game.wasm", start_scene: "s.scene")"#
            .to_vec(),
    );
    files.insert("s.scene".into(), b"(entities: [])".to_vec());
    files.insert("game.wasm".into(), wasm.into_bytes());
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

#[test]
#[ignore = "timed measurement for E-16; run with --ignored --nocapture"]
fn measure_2500_tiles_as_entities_versus_a_batch() {
    let assets = Assets::default();
    let mut world = tile_world(false);

    let propagate = median(|| propagate_transforms(&mut world));
    let mut list_len = 0;
    let render_list = median(|| {
        let list = ymer_runtime::build_render_list(&mut world, 16.0 / 9.0, &assets);
        list_len = list.sprite_items.len();
    });
    assert_eq!(list_len, (W * H) as usize);
    // Draw calls on the GPU: one per run of equal (texture, mesh) after the sort.
    let list = ymer_runtime::build_render_list(&mut world, 16.0 / 9.0, &assets);
    let runs = 1 + list
        .sprite_items
        .windows(2)
        .filter(|w| (w[0].texture, w[0].mesh) != (w[1].texture, w[1].mesh))
        .count();

    let grid: Vec<u32> = (0..H)
        .flat_map(|y| (0..W).map(move |x| tile_index(x, y)))
        .collect();
    let quad = assets.mesh(ymer_core::BUILTIN_QUAD);
    let tex = assets.texture("tiles.png");
    let mut n = 0;
    let batched = median(|| n = batch(&grid, quad, tex).len());
    assert_eq!(n, grid.len());

    // Every tile solid: the colliders a module's collision queries would scan.
    let mut game = idle_game();
    let solid = tile_world(true);
    let mut q = solid.try_query::<(&Transform, &Collider)>().unwrap();
    let tiles: Vec<(Transform, Collider)> = q.iter(&solid).map(|(t, c)| (*t, *c)).collect();
    for (t, c) in tiles {
        game.world_mut().spawn((t, GlobalTransform::default(), c));
    }
    let step = median(|| game.step(1.0 / 60.0).unwrap());
    let collision = game.collision_world();
    let query = median(|| {
        let _ = collision.move_aabb([25.0, 60.0], [0.4, 0.4], [3.0, -1.0]);
    });
    let mut empty = idle_game();
    let step_empty = median(|| empty.step(1.0 / 60.0).unwrap());

    println!("E-16 measurement, {} tiles, median of {RUNS} runs:", W * H);
    println!("  entities: propagate_transforms   {propagate:?}");
    println!("  entities: build_render_list      {render_list:?}  ({runs} GPU draw call(s))");
    println!("  batch:    draw items from a grid {batched:?}");
    println!("  step, idle module, no colliders  {step_empty:?}");
    println!("  step, idle module, 2 500 solid   {step:?}");
    println!("  one move_aabb over 2 500 boxes   {query:?}");
}
