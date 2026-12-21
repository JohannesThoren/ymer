//! Motorbyte utan beteendeförändring: samma spel körs med wasmtime och med wasmi (fast och lat
//! översättning), och världens tillstånd (`save_scene` som RON) jämförs efter varje block av
//! bildrutor. Spelet är Askr ur ett exporterat `game.pak` (Askrs e2e `e9_scenario` skriver det),
//! startat i ett rum (`scenes/run.scene`, seed 11) med ett fast tangentschema.
//!
//! `YMER_PARITY_PAK` pekar ut paketet; standard är `<target>/tmp/askr-e9/flyttad/game.pak`.
//! Saknas det hoppas testet över med ett meddelande (bygg det med Askrs e2e `e9_scenario`).
//! `YMER_PARITY_STEPS` (standard 300) väljer antal bildrutor.
//!
//! Dessutom: wasmtime spelar in modulens anrop och värdsvar (`ymer_script::trace`) under de
//! första 100 bildrutorna, och wasmi spelar upp dem utan värld; utdata ska vara byte för byte
//! lika. Inspelningen skrivs zstd-komprimerad till `<target>/tmp/askr-trace/askr-100.trace.zst`,
//! där 3DS-testbänken (`3ds/build.rs`) hämtar den.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use ymer_core::{AssetSource, Input};
use ymer_pak::PakArchive;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::launch::LaunchArgs;
use ymer_script::WasmEngine;

const DT: f32 = 1.0 / 60.0;
const BLOCK: usize = 25;

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")))
}

fn pak_path() -> PathBuf {
    if let Some(p) = std::env::var_os("YMER_PARITY_PAK") {
        return PathBuf::from(p);
    }
    target_dir().join("tmp/askr-e9/flyttad/game.pak")
}

/// Paketet, med startscenen bytt till rummet (som Askrs e2e gör).
struct RunFirst(PakArchive);

impl AssetSource for RunFirst {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let bytes = self.0.read(path)?;
        if path == "game.ron" {
            let text = String::from_utf8_lossy(&bytes).replace(
                "start_scene: \"scenes/menu.scene\"",
                "start_scene: \"scenes/run.scene\"",
            );
            return Ok(text.into_bytes());
        }
        Ok(bytes)
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0.list(prefix, extension)
    }
}

fn load(engine: WasmEngine) -> Option<GameRuntime> {
    let path = pak_path();
    let Ok(pak) = PakArchive::open(&path) else {
        eprintln!(
            "HOPPAR ÖVER: {} saknas (kör Askrs e2e e9_scenario eller sätt YMER_PARITY_PAK)",
            path.display()
        );
        return None;
    };
    let mut rt = GameRuntime::load_with_engine(Arc::new(RunFirst(pak)), &[], engine)
        .unwrap_or_else(|e| panic!("{engine:?}: {e:#}"));
    let mut launch = LaunchArgs::default();
    launch.set("seed", "11").unwrap();
    rt.set_launch_args(launch);
    rt.set_seed(11);
    Some(rt)
}

/// Tangentschemat: höger, ned, vänster, upp i 40 bildrutor var, om och om igen.
fn keys_for(frame: usize) -> &'static str {
    ["KeyD", "KeyS", "KeyA", "KeyW"][(frame / 40) % 4]
}

fn state_hash(rt: &mut GameRuntime) -> (u64, usize) {
    let scene = rt.save_scene();
    let entities = scene.entities.len();
    let ron = scene.to_ron().expect("scenen som RON");
    let mut h = DefaultHasher::new();
    ron.hash(&mut h);
    (h.finish(), entities)
}

struct Trail {
    hashes: Vec<(usize, u64, usize)>,
    fuel_per_step: f64,
    ms_per_step: f64,
}

fn run(engine: WasmEngine, steps: usize) -> Option<Trail> {
    run_traced(engine, steps, 0).map(|(trail, _)| trail)
}

/// Som `run`; spelar dessutom in de första `trace_frames` bildrutorna.
fn run_traced(
    engine: WasmEngine,
    steps: usize,
    trace_frames: usize,
) -> Option<(Trail, Option<Vec<u8>>)> {
    let mut rt = load(engine)?;
    let mut trace = None;
    if trace_frames > 0 {
        rt.module_mut().start_trace();
    }
    let mut hashes = Vec::new();
    let fuel0 = rt.module().fuel_spent();
    let start = Instant::now();
    for frame in 0..steps {
        let key = keys_for(frame);
        {
            let mut input = rt.world_mut().resource_mut::<Input>();
            if frame % 40 == 0 {
                for k in ["KeyD", "KeyS", "KeyA", "KeyW"] {
                    input.release(k);
                }
                input.press(key);
            }
        }
        if frame < trace_frames {
            let world = rt.world_mut();
            let entities = world.query::<()>().iter(world).count() as u32;
            rt.module_mut().trace_frame(frame as u32, entities);
        }
        rt.step(DT)
            .unwrap_or_else(|e| panic!("{engine:?}, bildruta {frame}: {e:#}"));
        if frame + 1 == trace_frames {
            trace = rt.module_mut().finish_trace();
        }
        rt.world_mut().resource_mut::<Input>().end_frame();
        if (frame + 1) % BLOCK == 0 {
            let (h, n) = state_hash(&mut rt);
            hashes.push((frame + 1, h, n));
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let fuel = rt.module().fuel_spent() - fuel0;
    Some((
        Trail {
            hashes,
            fuel_per_step: fuel as f64 / steps as f64,
            ms_per_step: ms / steps as f64,
        },
        trace,
    ))
}

fn steps() -> usize {
    std::env::var("YMER_PARITY_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(300)
}

#[test]
fn askr_runs_the_same_on_wasmtime_and_wasmi() {
    let steps = steps();
    let Some(reference) = run(WasmEngine::Wasmtime, steps) else {
        return;
    };
    println!(
        "wasmtime: {:.3} ms/steg, {:.0} bränsle/steg",
        reference.ms_per_step, reference.fuel_per_step
    );
    for engine in [WasmEngine::Wasmi, WasmEngine::WasmiLazy] {
        let trail = run(engine, steps).unwrap();
        println!(
            "{engine:?}: {:.3} ms/steg, {:.0} bränsle/steg",
            trail.ms_per_step, trail.fuel_per_step
        );
        for (a, b) in reference.hashes.iter().zip(&trail.hashes) {
            assert_eq!(
                a, b,
                "{engine:?} skiljer sig från wasmtime efter {} bildrutor (bildruta, hash, entiteter)",
                a.0
            );
        }
        assert_eq!(reference.hashes.len(), trail.hashes.len());
    }
    let (_, last, entities) = *reference.hashes.last().unwrap();
    println!("{steps} steg, sista hash {last:016x}, {entities} entiteter");
}

/// Testet måste kunna se en skillnad: ett annat tangentschema ger en annan hash.
#[test]
fn the_hash_sees_a_different_game() {
    let Some(mut a) = load(WasmEngine::Wasmtime) else {
        return;
    };
    let Some(mut b) = load(WasmEngine::Wasmtime) else {
        return;
    };
    b.world_mut().resource_mut::<Input>().press("KeyD");
    for _ in 0..60 {
        a.step(DT).unwrap();
        b.step(DT).unwrap();
    }
    assert_ne!(state_hash(&mut a).0, state_hash(&mut b).0);
}

const TRACE_FRAMES: usize = 100;

#[test]
fn a_wasmtime_trace_replays_identically_on_wasmi() {
    let Some((_, Some(trace))) = run_traced(WasmEngine::Wasmtime, TRACE_FRAMES, TRACE_FRAMES)
    else {
        return;
    };
    let wasm = PakArchive::open(pak_path())
        .unwrap()
        .read("askr_module.wasm")
        .unwrap();
    for engine in [
        WasmEngine::Wasmtime,
        WasmEngine::Wasmi,
        WasmEngine::WasmiLazy,
    ] {
        let mut module =
            ymer_script::GameModule::load_with_engine(&wasm, Default::default(), engine).unwrap();
        let summary = ymer_script::trace::replay(&mut module, trace.clone(), |_| {}).unwrap();
        assert_eq!(summary.frames.len(), TRACE_FRAMES, "{engine:?}");
        assert_eq!(
            summary.mismatches, 0,
            "{engine:?}: {:?}",
            summary.first_mismatch
        );
        let fuel: u64 = summary.frames.iter().map(|f| f.fuel).sum();
        let ms: f64 = summary.frames.iter().map(|f| f.ms).sum();
        let max = summary.frames.iter().map(|f| f.ms).fold(0.0, f64::max);
        let entities = summary.frames.last().unwrap().entities;
        println!(
            "uppspelning {engine:?}: {:.3} ms/bildruta (max {max:.3}), {} bränsle/bildruta, {entities} entiteter",
            ms / TRACE_FRAMES as f64,
            fuel / TRACE_FRAMES as u64
        );
    }
    // `bulk` skriver storleken i ramens huvud, så att 3DS kan reservera exakt (ymer-pak).
    let packed = zstd::bulk::compress(&trace[..], 19).unwrap();
    let dir = target_dir().join("tmp/askr-trace");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("askr-100.trace.zst"), &packed).unwrap();
    println!(
        "inspelning: {} kB, komprimerad {} kB",
        trace.len() / 1024,
        packed.len() / 1024
    );
}

/// En ändrad inspelning (ett annat slumptal) måste märkas.
#[test]
fn a_tampered_trace_is_noticed() {
    let Some((_, Some(trace))) = run_traced(WasmEngine::Wasmtime, 20, 20) else {
        return;
    };
    let wasm = PakArchive::open(pak_path())
        .unwrap()
        .read("askr_module.wasm")
        .unwrap();
    // Byt en byte i den sista utdatan: uppspelningen ska rapportera en skillnad.
    let mut bad = trace.clone();
    let last = bad.len() - 1;
    bad[last] ^= 0xff;
    let mut module =
        ymer_script::GameModule::load_with_engine(&wasm, Default::default(), WasmEngine::Wasmi)
            .unwrap();
    let summary = ymer_script::trace::replay(&mut module, bad, |_| {}).unwrap();
    assert_eq!(summary.mismatches, 1, "{:?}", summary.first_mismatch);
}
