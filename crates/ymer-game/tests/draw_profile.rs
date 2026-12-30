//! P5c (docs/3ds-plan.md): var 3DS-ritlistan går, mätt på skrivbordet. Inget krav, bara mätning:
//! `cargo test -p ymer-game --release --no-default-features --features wasmi --test draw_profile -- --ignored --nocapture`
//!
//! Samma väg som `3ds/src/bin/askr-3ds.rs`: `Handheld::draw`, `Sprites::batch` och `Sprites::upload`
//! i rummet (run.scene), plattform 3DS, `tiles=layer`. Tiderna är PC-tider: de säger var tiden går,
//! inte hur många ms det blir på ARM11.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy_ecs::system::RunSystemOnce;
use ymer_core::{AssetSource, Input, propagate_transforms};
use ymer_game::game_runtime::GameRuntime;
use ymer_game::handheld::{BOTTOM, Handheld, TOP, plain_page};
use ymer_game::launch::LaunchArgs;
use ymer_game::platform::Platform;
use ymer_game::render::{active_camera, build_render_list_sized, load_assets};
use ymer_gfx::Backend;
use ymer_pak::PakArchive;
use ymer_pica::sprites::Sprites;
use ymer_script::WasmEngine;

struct RunFirst(PakArchive);

impl AssetSource for RunFirst {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let bytes = self.0.read(path)?;
        if path == "game.ron" {
            return Ok(String::from_utf8_lossy(&bytes)
                .replace("scenes/menu.scene", "scenes/run.scene")
                .into_bytes());
        }
        Ok(bytes)
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0.list(prefix, extension)
    }
}

fn pak_path() -> PathBuf {
    std::env::var_os("YMER_GAME_PAK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target"))
                })
                .join("tmp/askr-e9/flyttad/game.pak")
        })
}

#[derive(Default)]
struct Sum {
    step: Duration,
    propagate: Duration,
    list: Duration,
    draw: Duration,
    batch: Duration,
    world_only: Duration,
    upload: Duration,
}

#[test]
#[ignore = "mätning"]
fn draw_profile() {
    let Ok(pak) = PakArchive::open(pak_path()) else {
        eprintln!("HOPPAR ÖVER: {} saknas", pak_path().display());
        return;
    };
    let engine = if WasmEngine::WasmiLazy.available() {
        WasmEngine::WasmiLazy
    } else {
        WasmEngine::default()
    };
    let mut rt =
        GameRuntime::load_for_platform(Arc::new(RunFirst(pak)), &[], engine, Platform::Nintendo3ds)
            .unwrap();
    let mut launch = LaunchArgs::default();
    launch.set("tiles", "layer").unwrap();
    launch.set("seed", "11").unwrap();
    rt.set_launch_args(launch);
    let mut sprites = Sprites::default();
    sprites.add_texture(&[255; 8 * 8 * 4], 8, 8, "vit");
    let assets = load_assets(&mut sprites, rt.source().as_ref());
    let mut host = Handheld::new(&mut rt, &mut sprites, &assets).unwrap();
    host.idle = Some(plain_page("Askr", &["a", "b"], &[("bag:toggle", "Väska")]));
    host.title = Some(plain_page("Askr", &["Tryck"], &[]));

    let status = "steg 34 ms (20+13)  rit 17  fps 15  heap 9,5 MB";
    let mut sum = Sum::default();
    let (mut changes, mut changed_draw, mut still_draw) = (0u32, Duration::ZERO, Duration::ZERO);
    let mut revision = rt.ui_revision();
    let (mut n, mut quads, mut runs, mut ui_items) = (0u32, 0usize, 0usize, 0usize);
    // `YMER_PROFILE_PLAY=1`: går fram och tillbaka och använder förmågorna, så att striden och
    // gränssnittet rör sig; annars bara D hållen.
    let play = std::env::var_os("YMER_PROFILE_PLAY").is_some();
    // `YMER_PROFILE_BAG=1`: väskan öppnas (tangenten I) efter 20 bildrutor och förblir öppen.
    let bag = std::env::var_os("YMER_PROFILE_BAG").is_some();
    rt.world_mut().resource_mut::<Input>().press("KeyD");
    for frame in 0..160 {
        if play {
            let mut input = rt.world_mut().resource_mut::<Input>();
            let (go, back) = if (frame / 40) % 2 == 0 {
                ("KeyD", "KeyA")
            } else {
                ("KeyA", "KeyD")
            };
            input.release(back);
            input.press(go);
            for (i, key) in ["Digit1", "Digit2", "Digit3"].into_iter().enumerate() {
                if frame % 7 == i * 2 {
                    input.press(key);
                } else {
                    input.release(key);
                }
            }
        }
        if bag {
            let mut input = rt.world_mut().resource_mut::<Input>();
            if frame == 20 {
                input.press("KeyI");
            } else {
                input.release("KeyI");
            }
        }
        let t = Instant::now();
        host.input(&mut rt, 0, None);
        host.step(&mut rt, 0.05).unwrap();
        let step = t.elapsed();

        // Delarna för sig (samma arbete som `draw` gör, på en kopia av världen i samma läge).
        let t = Instant::now();
        rt.world_mut()
            .run_system_once(propagate_transforms)
            .unwrap();
        let propagate = t.elapsed();
        let t = Instant::now();
        let list = build_render_list_sized(rt.world_mut(), TOP.0, TOP.1, &assets);
        let list_time = t.elapsed();
        let _ = active_camera(rt.world_mut());
        let items = list.items.len() + list.sprite_items.len() + list.overlay_items.len();

        let t = Instant::now();
        let (top, bottom) = host.draw(&mut rt, &mut sprites, &assets, status);
        let draw = t.elapsed();
        let now = rt.ui_revision();
        if frame >= 60 {
            if now != revision {
                changes += 1;
                changed_draw += draw;
            } else {
                still_draw += draw;
            }
        }
        revision = now;
        let t = Instant::now();
        let a = sprites.batch(top, TOP.0, TOP.1);
        let b = sprites.batch(bottom, BOTTOM.0, BOTTOM.1);
        let batch = t.elapsed();
        let t = Instant::now();
        let wa = sprites.batch_world(top, TOP.0, TOP.1);
        let wb = sprites.batch_world(bottom, BOTTOM.0, BOTTOM.1);
        let world_only = t.elapsed();
        let _ = (wa, wb);
        let t = Instant::now();
        let mut pages = 0;
        sprites.upload(|_, _, _, _| pages += 1);
        let upload = t.elapsed();
        if frame >= 60 {
            n += 1;
            sum.step += step;
            sum.propagate += propagate;
            sum.list += list_time;
            sum.draw += draw;
            sum.batch += batch;
            sum.world_only += world_only;
            sum.upload += upload;
            quads += a.vertices.len() / 6 + b.vertices.len() / 6;
            runs += a.runs.len() + b.runs.len();
            ui_items += top.ui_items.len() + bottom.ui_items.len();
            let _ = (items, pages);
        }
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / f64::from(n);
    let entities = {
        let w = rt.world_mut();
        w.query::<()>().iter(w).count()
    };
    println!("scen {}  entiteter {entities}", rt.current_scene());
    println!(
        "per bildruta (ms, PC): steg {:.3}  propagate {:.3}  lista {:.3}  Handheld::draw {:.3}  batch (allt) {:.3}  batch (bara världen, UI cachat) {:.3}  upload {:.3}",
        ms(sum.step),
        ms(sum.propagate),
        ms(sum.list),
        ms(sum.draw),
        ms(sum.batch),
        ms(sum.world_only),
        ms(sum.upload)
    );
    println!(
        "UI-revision ändrad {changes} av {n} bildrutor; draw ändrad {:.3} ms, oförändrad {:.3} ms",
        changed_draw.as_secs_f64() * 1000.0 / f64::from(changes.max(1)),
        still_draw.as_secs_f64() * 1000.0 / f64::from((n - changes).max(1))
    );
    println!(
        "rutor/bildruta {}  anrop {}  ui-poster {}",
        quads / n as usize,
        runs / n as usize,
        ui_items / n as usize
    );
}

/// Vad en uppladdning av en ändrad textursida kostar (glyfatlasen när en ny glyf kommit): vänd
/// raderna och bricklägg hela sidan.
#[test]
#[ignore = "mätning"]
fn page_upload_cost() {
    for side in [256u32, 512] {
        let mut sprites = Sprites::default();
        let rgba = vec![200u8; (side * side * 4) as usize];
        let id = sprites.add_texture(&rgba, side, side, "sida");
        let mut n = 0;
        sprites.upload(|_, _, _, _| n += 1);
        let t = Instant::now();
        for _ in 0..20 {
            assert!(sprites.update_texture(id, &rgba, side, side));
            sprites.upload(|_, _, _, _| n += 1);
        }
        println!(
            "uppladdning {side}x{side}: {:.3} ms per sida (PC)",
            t.elapsed().as_secs_f64() * 1000.0 / 20.0
        );
    }
}
