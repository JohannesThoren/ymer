//! P5-underlag (docs/3ds-plan.md): var Askrs bildruta kostar. Inget krav, bara mätning:
//! `cargo test -p ymer-runtime --release --test askr_profile -- --ignored --nocapture`.
//!
//! 1. Bränsle per system och per värdimport, ur en inspelning av 100 bildrutor uppspelad med
//!    wasmtime (ungefär wasm-instruktioner) och wasmi (3DS-motorns mått).
//! 2. Entiteterna efter 100 bildrutor, grupperade efter sina komponenter (arketyper).
//!
//! `YMER_PROFILE_ARGS` ger spelet fler startargument, t.ex. `tiles=layer` (3DS-inställningen).
//! Samma paket och start som `engine_parity` (`YMER_PARITY_PAK`, rummet, seed 11, tangent D).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ymer_core::{AssetSource, Input};
use ymer_pak::PakArchive;
use ymer_runtime::game_runtime::GameRuntime;
use ymer_runtime::launch::LaunchArgs;
use ymer_script::{GameModule, WasmEngine};

const FRAMES: usize = 100;

fn pak_path() -> PathBuf {
    std::env::var_os("YMER_PARITY_PAK")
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

fn load(pak: PakArchive, engine: WasmEngine) -> GameRuntime {
    let args = std::env::var("YMER_PROFILE_ARGS").unwrap_or_default();
    load_with(pak, engine, &args)
}

fn load_with(pak: PakArchive, engine: WasmEngine, args: &str) -> GameRuntime {
    let mut rt = GameRuntime::load_with_engine(Arc::new(RunFirst(pak)), &[], engine).unwrap();
    let mut launch = LaunchArgs::default();
    launch.set("seed", "11").unwrap();
    for arg in args.split_whitespace() {
        let (key, value) = arg.split_once('=').expect("namn=värde");
        launch.set(key, value).unwrap();
    }
    rt.set_launch_args(launch);
    rt.set_seed(11);
    rt
}

/// Spelar in `frames` bildrutor (tangent D hålls ned) och ger inspelningen och runtimen.
fn record(frames: usize) -> Option<(Vec<u8>, Vec<u8>, GameRuntime)> {
    let Ok(pak) = PakArchive::open(pak_path()) else {
        eprintln!("HOPPAR ÖVER: {} saknas", pak_path().display());
        return None;
    };
    let wasm = pak.read("askr_module.wasm").unwrap();
    let mut rt = load(pak, WasmEngine::Wasmtime);
    rt.module_mut().start_trace();
    rt.world_mut().resource_mut::<Input>().press("KeyD");
    for frame in 0..frames {
        let world = rt.world_mut();
        let entities = world.query::<()>().iter(world).count() as u32;
        rt.module_mut().trace_frame(frame as u32, entities);
        rt.step(1.0 / 60.0).unwrap();
        rt.world_mut().resource_mut::<Input>().end_frame();
    }
    let trace = rt.module_mut().finish_trace().unwrap();
    Some((wasm, trace, rt))
}

fn replay(wasm: &[u8], trace: &[u8], engine: WasmEngine) -> ymer_script::trace::ReplaySummary {
    let mut module = GameModule::load_with_engine(wasm, Default::default(), engine).unwrap();
    let summary = ymer_script::trace::replay(&mut module, trace.to_vec(), |_| {}).unwrap();
    assert_eq!(summary.mismatches, 0);
    summary
}

#[test]
#[ignore = "mätning, körs för hand"]
fn where_askrs_frame_goes() {
    // Stationärt läge: bildrutorna 50-99 = (100 bildrutor) - (50 bildrutor); spelet är
    // deterministiskt, så de 50 första är lika i båda.
    const HALF: usize = FRAMES / 2;
    let Some((wasm, full, mut rt)) = record(FRAMES) else {
        return;
    };
    let (_, first, _) = record(HALF).unwrap();
    let per = |engine| {
        let a = replay(&wasm, &full, engine);
        let b = replay(&wasm, &first, engine);
        let mut out: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for (name, stats) in &a.per_call {
            let early = b.per_call.get(name).map_or((0, 0), |c| (c.count, c.fuel));
            out.insert(name.clone(), (stats.count - early.0, stats.fuel - early.1));
        }
        let mut hosts: BTreeMap<String, u64> = BTreeMap::new();
        for (name, n) in &a.host_calls {
            hosts.insert(
                name.clone(),
                n - b.host_calls.get(name).copied().unwrap_or(0),
            );
        }
        (out, hosts)
    };
    let (wt, wt_hosts) = per(WasmEngine::Wasmtime);
    let (wi, _) = per(WasmEngine::Wasmi);
    let n = (FRAMES - HALF) as u64;
    let total_wt: u64 = wt.values().map(|c| c.1).sum();
    let total_wi: u64 = wi.values().map(|c| c.1).sum();
    let mut rows: Vec<_> = wt.iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.1));
    println!(
        "\nBildrutorna {HALF}-{} (stationärt), per bildruta:",
        FRAMES - 1
    );
    println!(
        "\n| System / anrop | anrop | wasm-instr (wasmtime) | andel | wasmi-bränsle | andel |"
    );
    println!("|---|---:|---:|---:|---:|---:|");
    for (name, (count, fuel)) in rows {
        let wi_fuel = wi.get(name).map_or(0, |c| c.1);
        if *count == 0 {
            continue;
        }
        println!(
            "| {name} | {} | {} | {:.1} % | {} | {:.1} % |",
            count / n,
            fuel / n,
            100.0 * *fuel as f64 / total_wt as f64,
            wi_fuel / n,
            100.0 * wi_fuel as f64 / total_wi as f64
        );
    }
    println!(
        "| **summa** | | **{}** | | **{}** | |",
        total_wt / n,
        total_wi / n
    );
    let mut hosts: Vec<_> = wt_hosts.iter().filter(|h| *h.1 > 0).collect();
    hosts.sort_by(|a, b| b.1.cmp(a.1));
    println!("\n| Värdimport | anrop/bildruta |");
    println!("|---|---:|");
    for (name, k) in hosts {
        println!("| {name} | {:.1} |", *k as f64 / n as f64);
    }

    // Arketyper efter 100 bildrutor: registrerade komponenter per entitet (scenens vy).
    let scene = rt.save_scene();
    let mut kinds: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for e in &scene.entities {
        let mut names: Vec<&str> = e
            .components
            .keys()
            .chain(e.dynamic.keys())
            .map(String::as_str)
            .collect();
        names.sort();
        let entry = kinds.entry(names.join(", ")).or_default();
        entry.0 += 1;
        // Spritens textur (mappen), för att se vad de många entiteterna är.
        if let Some(sprite) = e.components.get("Sprite") {
            let text = sprite.get_ron();
            let tex = text
                .split_once("texture:")
                .and_then(|(_, rest)| rest.split('"').nth(1))
                .unwrap_or("")
                .to_string();
            // Filnamnet utan ändelse och avslutande siffror (golv_3.png -> golv).
            let file = tex.rsplit('/').next().unwrap_or(&tex);
            let stem = file.split('.').next().unwrap_or(file);
            let short = stem
                .trim_end_matches(|c: char| c.is_ascii_digit() || c == '_')
                .to_string();
            *entry.1.entry(short).or_default() += 1;
        }
    }
    let total: usize = kinds.values().map(|k| k.0).sum();
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1.0));
    println!("\n| Antal | Komponenter (arketyp) | Sprite-texturer (fil: antal) |");
    println!("|---:|---|---|");
    for (k, (count, tex)) in kinds {
        let mut tex: Vec<_> = tex.into_iter().collect();
        tex.sort_by_key(|t| std::cmp::Reverse(t.1));
        let tex: Vec<String> = tex
            .iter()
            .take(4)
            .map(|(t, c)| format!("{t}: {c}"))
            .collect();
        println!("| {count} | {k} | {} |", tex.join(", "));
    }
    println!("| **{total}** | | |");
}

/// Motorns del per system (`GameRuntime::frame_profile`), bildrutorna 50-99, med wasmi lat
/// översättning som på 3DS. Plus det som inte är en del av steget: transformpropagering och
/// ritlistan (fönstret och 3DS gör dem före varje bild).
#[test]
#[ignore = "mätning, körs för hand"]
fn where_the_engine_time_goes() {
    use bevy_ecs::system::RunSystemOnce;
    const HALF: usize = FRAMES / 2;
    let Ok(pak) = PakArchive::open(pak_path()) else {
        eprintln!("HOPPAR ÖVER: {} saknas", pak_path().display());
        return;
    };
    let mut rt = load(pak, WasmEngine::WasmiLazy);
    rt.world_mut().resource_mut::<Input>().press("KeyD");
    let mut sums: BTreeMap<String, (f64, f64, usize)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    let (mut propagate, mut list_ms) = (0.0, 0.0);
    let assets = ymer_render::Assets::default();
    for frame in 0..FRAMES {
        rt.step(1.0 / 60.0).unwrap();
        rt.world_mut().resource_mut::<Input>().end_frame();
        let t = std::time::Instant::now();
        rt.world_mut()
            .run_system_once(ymer_core::propagate_transforms)
            .unwrap();
        let p = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        let list = ymer_runtime::build_render_list_sized(rt.world_mut(), 400, 240, &assets);
        let l = t.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(list);
        if frame < HALF {
            continue;
        }
        propagate += p;
        list_ms += l;
        for phase in rt.frame_profile() {
            if !sums.contains_key(&phase.name) {
                order.push(phase.name.clone());
            }
            let e = sums.entry(phase.name.clone()).or_default();
            e.0 += phase.engine_ms;
            e.1 += phase.module_ms;
            e.2 += 1;
        }
    }
    let n = (FRAMES - HALF) as f64;
    let mut rows: Vec<_> = sums.iter().collect();
    rows.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    let engine: f64 = sums.values().map(|v| v.0).sum::<f64>() / n;
    let module: f64 = sums.values().map(|v| v.1).sum::<f64>() / n;
    println!(
        "\nMotor per bildruta (PC, wasmi lat, bildrutorna {HALF}-{}):",
        FRAMES - 1
    );
    println!("\n| Del | motor ms | andel | modul ms |");
    println!("|---|---:|---:|---:|");
    for (name, (e, m, _)) in rows {
        println!(
            "| {name} | {:.3} | {:.1} % | {:.3} |",
            e / n,
            100.0 * e / n / engine,
            m / n
        );
    }
    println!("| **steget** | **{engine:.3}** | | **{module:.3}** |");
    println!(
        "| (transformpropagering, före bild) | {:.3} | | |",
        propagate / n
    );
    println!(
        "| (ritlistan 400x240, före bild) | {:.3} | | |",
        list_ms / n
    );
}

/// Första steget (laddningsspiken) och ritningens förarbete, med en entitet per ruta och med
/// rutlager (E-16, `--tiles layer`).
#[test]
#[ignore = "mätning, körs för hand"]
fn first_step_and_render_prep() {
    use bevy_ecs::system::RunSystemOnce;
    let assets = ymer_render::Assets::default();
    for args in ["", "tiles=layer"] {
        let Ok(pak) = PakArchive::open(pak_path()) else {
            eprintln!("HOPPAR ÖVER: {} saknas", pak_path().display());
            return;
        };
        let mut rt = load_with(pak, WasmEngine::WasmiLazy, args);
        let t = std::time::Instant::now();
        rt.step(1.0 / 60.0).unwrap();
        let first = t.elapsed().as_secs_f64() * 1000.0;
        let fuel: u64 = rt.frame_profile().iter().map(|p| p.fuel).sum();
        for _ in 0..60 {
            rt.step(1.0 / 60.0).unwrap();
        }
        let mut total = 0.0;
        let mut items = 0;
        for _ in 0..50 {
            let t = std::time::Instant::now();
            rt.world_mut()
                .run_system_once(ymer_core::propagate_transforms)
                .unwrap();
            let list = ymer_runtime::build_render_list_sized(rt.world_mut(), 400, 240, &assets);
            total += t.elapsed().as_secs_f64() * 1000.0;
            items = list.len();
        }
        println!(
            "[{args}] första steget {first:.1} ms ({fuel} bränsle); transformer + ritlista {:.3} ms, {items} ritobjekt",
            total / 50.0
        );
    }
}
