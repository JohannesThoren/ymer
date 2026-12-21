//! Provfall för 3DS-testbänken (`3ds/`, binären `ymer-testbed`).
//!
//! Varje fall är en vanlig funktion utan plattformsberoenden, så att samma fall körs på
//! skrivbordet (`cargo test -p ymer-probe`) och på konsolen. Testbänken mäter tid och minne runt
//! anropet; fallet själv rapporterar vad bara det vet (bränsle, linjärt minne, antal).
//!
//! Ett fall som saknar sin indata (t.ex. `game.pak` på SD-kortet) ger [`Verdict::Skip`], inte
//! fel: det ska synas att det inte kördes.

use anyhow::{Context, Result, bail, ensure};
use wasmi::{
    CompilationMode, Config, Engine, ExternType, Instance, Linker, Module, Store, TypedFunc, Val,
};

/// Varifrån fallen hämtar filer. Testbänken läser SD-kortet (med inbyggd reserv), testerna
/// skrivbordets målkatalog.
pub trait Files {
    /// `askr_module.wasm`, om den finns.
    fn askr_wasm(&self) -> Option<Vec<u8>>;
    /// Ett exporterat `game.pak`, om det finns.
    fn game_pak(&self) -> Option<Vec<u8>>;
    /// En inspelning av Askrs första 100 bildrutor (zstd-komprimerad `ymer_script::trace`), gjord
    /// med samma `game.pak` (ymer-runtimes test `engine_parity`).
    fn askr_trace(&self) -> Option<Vec<u8>> {
        None
    }
}

/// Utfallet av ett fall.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Pass,
    Fail,
    /// Indata saknas; fallet kördes inte.
    Skip,
}

/// Det ett fall rapporterar, utöver tiden som testbänken mäter.
#[derive(Debug, Clone)]
pub struct Report {
    pub verdict: Verdict,
    /// En rad, högst ca 38 tecken för att rymmas på undre skärmen.
    pub detail: String,
    /// Förbrukat wasm-bränsle (ungefär antal instruktioner), om fallet körde wasm.
    pub fuel: Option<u64>,
    /// Modulens linjära minne efteråt, i byte.
    pub linear_bytes: Option<usize>,
    /// Antal värdanrop, om fallet mätte dem.
    pub host_calls: Option<u64>,
    /// Fler rader att visa (t.ex. tid per bildruta).
    pub extra: Vec<String>,
}

impl Report {
    fn pass(detail: impl Into<String>) -> Self {
        Report {
            verdict: Verdict::Pass,
            detail: detail.into(),
            fuel: None,
            linear_bytes: None,
            host_calls: None,
            extra: Vec::new(),
        }
    }

    fn skip(detail: impl Into<String>) -> Self {
        Report {
            verdict: Verdict::Skip,
            ..Report::pass(detail)
        }
    }
}

/// Ett namngivet fall.
pub struct Case {
    pub name: &'static str,
    pub run: fn(&dyn Files) -> Result<Report>,
}

/// Kör ett fall; ett fel blir [`Verdict::Fail`] med felet som detalj (ingen panik ut).
pub fn run_case(case: &Case, files: &dyn Files) -> Report {
    match (case.run)(files) {
        Ok(report) => report,
        Err(err) => Report {
            verdict: Verdict::Fail,
            ..Report::pass(format!("{err:#}"))
        },
    }
}

/// Alla fall, i menyns ordning.
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "minne: storsta block",
            run: largest_block,
        },
        Case {
            name: "minne: totalt ledigt",
            run: total_free,
        },
        Case {
            name: "wasmi-fib",
            run: wasmi_fib,
        },
        Case {
            name: "wasmi-minnesloop",
            run: wasmi_memory_loop,
        },
        Case {
            name: "wasmi-vardanrop",
            run: wasmi_host_calls,
        },
        Case {
            name: "askr: kompilera (eager)",
            run: askr_compile_eager,
        },
        Case {
            name: "askr: kompilera (lazy)",
            run: askr_compile_lazy,
        },
        Case {
            name: "askr: instansiera+describe",
            run: askr_instantiate_describe,
        },
        Case {
            name: "askr: Guest laddar (eager)",
            run: guest_load_eager,
        },
        Case {
            name: "askr: Guest laddar (lazy)",
            run: guest_load_lazy,
        },
        Case {
            name: "askr: 100 steg (lazy)",
            run: steps_lazy,
        },
        Case {
            name: "askr: 100 steg (eager)",
            run: steps_eager,
        },
        Case {
            name: "askr: GameRuntime laddar",
            run: runtime_load,
        },
        Case {
            name: "askr: GameRuntime 30 steg",
            run: runtime_steps,
        },
        Case {
            name: "askr: 30 steg, gamla rutor",
            run: runtime_steps_tile_entities,
        },
        Case {
            name: "pak: zstd (ren Rust)",
            run: pak_zstd_pure,
        },
        Case {
            name: "pak: game.pak",
            run: pak_game,
        },
        Case {
            name: "mod: trasigt .pak",
            run: mod_garbage_pak,
        },
        Case {
            name: "ecs: 2500 entiteter",
            run: ecs_2500,
        },
        Case {
            name: "ui: layout",
            run: ui_layout,
        },
    ]
}

/// Högsta mängd minnesfallen provar (på skrivbordet finns mer än så).
const PROBE_LIMIT: usize = 256 * 1024 * 1024;

/// Största sammanhängande block som går att allokera: fördubblar från 1 MiB tills det
/// misslyckas, och letar sedan binärt mellan sista lyckade och första misslyckade (64 kB
/// noggrannhet). Använder `try_reserve_exact`, så ett misslyckande är ett svar och ingen krasch.
fn largest_block(_: &dyn Files) -> Result<Report> {
    let fits = |n: usize| Vec::<u8>::new().try_reserve_exact(n).is_ok();
    let mut ok = 0usize;
    let mut size = 1024 * 1024;
    while size <= PROBE_LIMIT && fits(size) {
        ok = size;
        size *= 2;
    }
    let mut bad = size.min(PROBE_LIMIT + 1);
    while bad - ok > 64 * 1024 {
        let mid = ok + (bad - ok) / 2;
        if fits(mid) { ok = mid } else { bad = mid }
    }
    let note = if ok >= PROBE_LIMIT { " (taket)" } else { "" };
    Ok(Report::pass(format!("{} kB i ett block{note}", ok / 1024)))
}

/// Allt ledigt minne: tar 256 kB-block tills det tar slut, räknar och lämnar tillbaka allt.
fn total_free(_: &dyn Files) -> Result<Report> {
    const CHUNK: usize = 256 * 1024;
    let mut held: Vec<Vec<u8>> = Vec::new();
    if held.try_reserve(PROBE_LIMIT / CHUNK).is_err() {
        bail!("kunde inte reservera listan");
    }
    while held.len() * CHUNK < PROBE_LIMIT {
        let mut block = Vec::new();
        if block.try_reserve_exact(CHUNK).is_err() {
            break;
        }
        held.push(block);
    }
    let total = held.len() * CHUNK;
    drop(held);
    let note = if total >= PROBE_LIMIT { " (taket)" } else { "" };
    Ok(Report::pass(format!("{} kB ledigt{note}", total / 1024)))
}

/// Bränsle per anrop i fallen; långt över vad de behöver.
const FUEL: u64 = 10_000_000_000;

fn engine(mode: CompilationMode) -> Engine {
    let mut config = Config::default();
    // Samma bränslemodell som runtimen ska använda; utan bränsle kan en loop aldrig avbrytas.
    config.consume_fuel(true);
    config.compilation_mode(mode);
    Engine::new(&config)
}

fn store<T>(engine: &Engine, data: T) -> Result<Store<T>> {
    let mut store = Store::new(engine, data);
    store.set_fuel(FUEL)?;
    Ok(store)
}

fn used_fuel<T>(store: &Store<T>) -> Result<u64> {
    Ok(FUEL - store.get_fuel()?)
}

fn wat_module(engine: &Engine, wat: &str) -> Result<Module> {
    // Med wasmi:s `wat` tolkar `Module::new` även textformatet.
    Module::new(engine, wat.as_bytes()).context("kompilera wat")
}

const FIB_N: u32 = 24;
const FIB_EXPECTED: u32 = 46_368;

/// Rekursiv fib: anrop och aritmetik i tolken. Bränslet delat med tiden ger instruktioner/s.
fn wasmi_fib(_: &dyn Files) -> Result<Report> {
    let engine = engine(CompilationMode::Eager);
    let module = wat_module(
        &engine,
        r#"(module
            (func $fib (export "fib") (param $n i32) (result i32)
              (if (result i32) (i32.lt_u (local.get $n) (i32.const 2))
                (then (local.get $n))
                (else (i32.add
                  (call $fib (i32.sub (local.get $n) (i32.const 1)))
                  (call $fib (i32.sub (local.get $n) (i32.const 2))))))))"#,
    )?;
    let mut store = store(&engine, ())?;
    let instance = Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module)?;
    let fib: TypedFunc<u32, u32> = instance.get_typed_func(&store, "fib")?;
    let value = fib.call(&mut store, FIB_N)?;
    ensure!(
        value == FIB_EXPECTED,
        "fib({FIB_N}) = {value}, väntade {FIB_EXPECTED}"
    );
    let fuel = used_fuel(&store)?;
    Ok(Report {
        fuel: Some(fuel),
        ..Report::pass(format!("fib({FIB_N})={value}"))
    })
}

const LOOP_BYTES: u32 = 1024 * 1024;

/// Skriver och summerar 1 MiB linjärt minne (laddningar och lagringar i tolken).
fn wasmi_memory_loop(_: &dyn Files) -> Result<Report> {
    let engine = engine(CompilationMode::Eager);
    let module = wat_module(
        &engine,
        r#"(module
            (memory (export "memory") 17)
            (func (export "run") (param $len i32) (result i32)
              (local $i i32) (local $sum i32)
              (block $done (loop $fill
                (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
                (i32.store8 (local.get $i) (local.get $i))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br $fill)))
              (local.set $i (i32.const 0))
              (block $done2 (loop $sum
                (br_if $done2 (i32.ge_u (local.get $i) (local.get $len)))
                (local.set $sum (i32.add (local.get $sum) (i32.load8_u (local.get $i))))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br $sum)))
              (local.get $sum)))"#,
    )?;
    let mut store = store(&engine, ())?;
    let instance = Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module)?;
    let run: TypedFunc<u32, u32> = instance.get_typed_func(&store, "run")?;
    let sum = run.call(&mut store, LOOP_BYTES)?;
    // Varje byte är i % 256: summan över 4096 hela varv av 0..=255.
    let expected = (LOOP_BYTES / 256) * (255 * 256 / 2);
    ensure!(sum == expected, "summa {sum}, väntade {expected}");
    let memory = instance
        .get_memory(&store, "memory")
        .context("memory saknas")?;
    Ok(Report {
        fuel: Some(used_fuel(&store)?),
        linear_bytes: Some(memory.data_size(&store)),
        ..Report::pass("1 MiB skriv+summera")
    })
}

const HOST_CALLS: u32 = 100_000;

/// Anropar en värdfunktion 100 000 gånger: kostnaden för modulens importer (`key_down` m.fl.).
fn wasmi_host_calls(_: &dyn Files) -> Result<Report> {
    let engine = engine(CompilationMode::Eager);
    let module = wat_module(
        &engine,
        r#"(module
            (import "ymer" "random_u32" (func $r (result i32)))
            (func (export "run") (param $n i32) (result i32)
              (local $acc i32)
              (block $done (loop $l
                (br_if $done (i32.eqz (local.get $n)))
                (local.set $acc (i32.xor (local.get $acc) (call $r)))
                (local.set $n (i32.sub (local.get $n) (i32.const 1)))
                (br $l)))
              (local.get $acc)))"#,
    )?;
    let mut store = store(&engine, 0u64)?;
    let mut linker = Linker::<u64>::new(&engine);
    linker.func_wrap(
        "ymer",
        "random_u32",
        |mut caller: wasmi::Caller<'_, u64>| -> u32 {
            *caller.data_mut() += 1;
            *caller.data() as u32
        },
    )?;
    let instance = linker.instantiate_and_start(&mut store, &module)?;
    let run: TypedFunc<u32, u32> = instance.get_typed_func(&store, "run")?;
    run.call(&mut store, HOST_CALLS)?;
    let calls = *store.data();
    ensure!(
        calls == u64::from(HOST_CALLS),
        "{calls} anrop, väntade {HOST_CALLS}"
    );
    Ok(Report {
        fuel: Some(used_fuel(&store)?),
        host_calls: Some(calls),
        ..Report::pass(format!("{calls} vardanrop"))
    })
}

fn askr_bytes(files: &dyn Files) -> Option<Vec<u8>> {
    files.askr_wasm().filter(|b| !b.is_empty())
}

fn askr_compile(files: &dyn Files, mode: CompilationMode) -> Result<Report> {
    let Some(wasm) = askr_bytes(files) else {
        return Ok(Report::skip("askr_module.wasm saknas"));
    };
    let engine = engine(mode);
    let module = Module::new(&engine, &wasm[..]).context("kompilera askr_module.wasm")?;
    let imports = module.imports().count();
    let exports = module.exports().count();
    Ok(Report::pass(format!(
        "{} kB, {imports} imp, {exports} exp",
        wasm.len() / 1024
    )))
}

fn askr_compile_eager(files: &dyn Files) -> Result<Report> {
    askr_compile(files, CompilationMode::Eager)
}

fn askr_compile_lazy(files: &dyn Files) -> Result<Report> {
    askr_compile(files, CompilationMode::LazyTranslation)
}

/// Instansierar Askrs modul med stubbar för alla importer (de svarar noll/inget), kontrollerar
/// `ymer_abi_version` = 1 och läser `ymer_describe`-JSON:en. Inga system körs här.
pub fn askr_instantiate_describe(files: &dyn Files) -> Result<Report> {
    let Some(wasm) = askr_bytes(files) else {
        return Ok(Report::skip("askr_module.wasm saknas"));
    };
    let engine = engine(CompilationMode::Eager);
    let module = Module::new(&engine, &wasm[..]).context("kompilera")?;
    let mut linker = Linker::<()>::new(&engine);
    let mut stubbed = 0;
    for import in module.imports() {
        let ExternType::Func(ty) = import.ty() else {
            bail!(
                "import {}::{} är inte en funktion",
                import.module(),
                import.name()
            );
        };
        let results: Vec<_> = ty.results().to_vec();
        linker.func_new(
            import.module(),
            import.name(),
            ty.clone(),
            move |_, _, out: &mut [Val]| {
                for (slot, ty) in out.iter_mut().zip(&results) {
                    *slot = Val::default_for_ty(*ty);
                }
                Ok(())
            },
        )?;
        stubbed += 1;
    }
    let mut store = store(&engine, ())?;
    let instance: Instance = linker
        .instantiate_and_start(&mut store, &module)
        .context("instansiera")?;
    let version: TypedFunc<(), u32> = instance.get_typed_func(&store, "ymer_abi_version")?;
    let version = version.call(&mut store, ())?;
    ensure!(version == 1, "ymer_abi_version = {version}, väntade 1");
    let describe: TypedFunc<(), u64> = instance.get_typed_func(&store, "ymer_describe")?;
    let packed = describe.call(&mut store, ())?;
    let (ptr, len) = ((packed >> 32) as usize, (packed & 0xffff_ffff) as usize);
    let memory = instance
        .get_memory(&store, "memory")
        .context("memory saknas")?;
    let json = memory
        .data(&store)
        .get(ptr..ptr + len)
        .context("describe pekar utanför minnet")?;
    let json = std::str::from_utf8(json).context("describe är inte UTF-8")?;
    ensure!(
        json.trim_start().starts_with('{'),
        "describe är inte ett JSON-objekt"
    );
    // Grovt antal system utan att dra in serde_json: varje system har ett "id".
    let systems = json.matches("\"id\"").count();
    Ok(Report {
        fuel: Some(used_fuel(&store)?),
        linear_bytes: Some(memory.data_size(&store)),
        ..Report::pass(format!(
            "abi 1, {stubbed} stubbar, describe {len} B, ~{systems} id"
        ))
    })
}

/// Gränser för modulen på en konsol med 64 MB: linjärt minne högst 32 MiB, så att en modul som
/// växer för mycket får `memory.grow` = -1 (och en trap) i stället för att ta allt appminne.
const CONSOLE_LIMITS: ymer_script::Limits = ymer_script::Limits {
    fuel: 1_000_000_000,
    max_memory_bytes: 32 * 1024 * 1024,
};

/// Askrs modul ur `game.pak` (inspelningen är gjord med just den).
fn pak_wasm(files: &dyn Files) -> Result<Option<Vec<u8>>> {
    let Some(bytes) = files.game_pak() else {
        return Ok(None);
    };
    let pak = ymer_pak::PakArchive::from_bytes(bytes)?;
    Ok(Some(ymer_core::AssetSource::read(
        &pak,
        "askr_module.wasm",
    )?))
}

/// `ymer_script::GameModule` med wasmi: kompilera, instansiera med motorns riktiga
/// värdfunktioner, `ymer_abi_version` och `ymer_describe` (tolkad till en `Description`).
fn guest_load(files: &dyn Files, engine: ymer_script::WasmEngine) -> Result<Report> {
    let Some(wasm) = pak_wasm(files)? else {
        return Ok(Report::skip("game.pak saknas"));
    };
    let module = ymer_script::GameModule::load_with_engine(&wasm, CONSOLE_LIMITS, engine)?;
    let d = module.description();
    Ok(Report {
        fuel: Some(module.fuel_spent()),
        ..Report::pass(format!(
            "{} system, {} komponenter",
            d.systems.len(),
            d.components.len()
        ))
    })
}

fn guest_load_eager(files: &dyn Files) -> Result<Report> {
    guest_load(files, ymer_script::WasmEngine::Wasmi)
}

fn guest_load_lazy(files: &dyn Files) -> Result<Report> {
    guest_load(files, ymer_script::WasmEngine::WasmiLazy)
}

/// Spelar upp Askrs 100 inspelade bildrutor med wasmi: modulens del av varje bildruta (alla
/// system och UI:t, värdsvaren ur inspelningen), utan ECS, världsbygge och rendering. Utdata
/// måste vara byte för byte samma som när wasmtime spelade in.
fn steps(files: &dyn Files, engine: ymer_script::WasmEngine) -> Result<Report> {
    let Some(packed) = files.askr_trace() else {
        return Ok(Report::skip("inspelningen saknas"));
    };
    let Some(wasm) = pak_wasm(files)? else {
        return Ok(Report::skip("game.pak saknas"));
    };
    // 32 MiB är en övre gräns; bufferten reserveras efter ramens angivna storlek (ca 2,7 MB).
    let trace = ymer_pak::decompress_pure(&packed, 32 * 1024 * 1024)?;
    drop(packed);
    let mut module = ymer_script::GameModule::load_with_engine(&wasm, CONSOLE_LIMITS, engine)?;
    drop(wasm);
    let load_fuel = module.fuel_spent();
    let summary = ymer_script::trace::replay(&mut module, trace, |_| {})?;
    ensure!(
        summary.mismatches == 0,
        "{} avvikelser: {}",
        summary.mismatches,
        summary.first_mismatch.unwrap_or_default()
    );
    let frames = &summary.frames;
    ensure!(!frames.is_empty(), "inspelningen har inga bildrutor");
    let n = frames.len() as f64;
    let mean = frames.iter().map(|f| f.ms).sum::<f64>() / n;
    let max = frames.iter().map(|f| f.ms).fold(0.0, f64::max);
    let mut sorted: Vec<f64> = frames.iter().map(|f| f.ms).collect();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    // Andra halvan: efter uppstarten (nivåbygge, lat översättning).
    let tail = &frames[frames.len() / 2..];
    let tail_mean = tail.iter().map(|f| f.ms).sum::<f64>() / tail.len() as f64;
    let fuel: u64 = frames.iter().map(|f| f.fuel).sum();
    let fuel_per = fuel / frames.len() as u64;
    let tail_fuel = tail.iter().map(|f| f.fuel).sum::<u64>() / tail.len() as u64;
    let calls = frames.iter().map(|f| f.calls).max().unwrap_or(0);
    let entities = frames.last().map_or(0, |f| f.entities);
    Ok(Report {
        fuel: Some(fuel),
        extra: vec![
            format!("  ms/bildruta medel {mean:.1} median {median:.1} max {max:.1}"),
            format!("  andra halvan medel {tail_mean:.1} ms"),
            format!("  bransle/bildruta {fuel_per} (andra halvan {tail_fuel})"),
            format!("  {entities} entiteter, {calls} anrop/bildruta, 0 avvikelser"),
            format!("  laddning {load_fuel} bransle"),
        ],
        ..Report::pass(format!(
            "{} bildrutor, medel {mean:.1} ms, max {max:.0} ms",
            frames.len()
        ))
    })
}

fn steps_lazy(files: &dyn Files) -> Result<Report> {
    steps(files, ymer_script::WasmEngine::WasmiLazy)
}

fn steps_eager(files: &dyn Files) -> Result<Report> {
    steps(files, ymer_script::WasmEngine::Wasmi)
}

/// `game.pak` med startscenen bytt till rummet (`scenes/run.scene`), som Askrs e2e.
struct RunFirst(ymer_pak::PakArchive);

impl ymer_core::AssetSource for RunFirst {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let bytes = ymer_core::AssetSource::read(&self.0, path)?;
        if path == "game.ron" {
            return Ok(String::from_utf8_lossy(&bytes)
                .replace("scenes/menu.scene", "scenes/run.scene")
                .into_bytes());
        }
        Ok(bytes)
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        ymer_core::AssetSource::list(&self.0, prefix, extension)
    }
}

/// Hela `GameRuntime` (ymer-game) med wasmi lat översättning, Askr i rummet med seed 11.
/// `tiles`: hur Askr bygger rummens rutor, `layer` (en entitet per rum, 3DS-inställningen) eller
/// `entities` (en per ruta, som på skrivbordet).
fn askr_runtime(
    files: &dyn Files,
    tiles: &str,
) -> Result<Option<ymer_game::game_runtime::GameRuntime>> {
    let Some(bytes) = files.game_pak() else {
        return Ok(None);
    };
    let pak = ymer_pak::PakArchive::from_bytes(bytes)?;
    let mut rt = ymer_game::game_runtime::GameRuntime::load_with_engine(
        std::sync::Arc::new(RunFirst(pak)),
        &[],
        ymer_script::WasmEngine::WasmiLazy,
    )?;
    let mut launch = ymer_game::launch::LaunchArgs::default();
    launch.set("seed", "11")?;
    launch.set("tiles", tiles)?;
    rt.set_launch_args(launch);
    rt.set_seed(11);
    Ok(Some(rt))
}

fn entity_count(rt: &mut ymer_game::game_runtime::GameRuntime) -> usize {
    let world = rt.world_mut();
    world.query::<()>().iter(world).count()
}

fn runtime_load(files: &dyn Files) -> Result<Report> {
    let Some(mut rt) = askr_runtime(files, "layer")? else {
        return Ok(Report::skip("game.pak saknas"));
    };
    let systems = rt.module().description().systems.len();
    let fuel = rt.module().fuel_spent();
    let entities = entity_count(&mut rt);
    Ok(Report {
        fuel: Some(fuel),
        ..Report::pass(format!("run.scene: {entities} ent, {systems} system"))
    })
}

const RUNTIME_STEPS: usize = 30;

/// Hela steget (ECS, rader, modulens system, kommandon, UI, kollision), inte bara modulens del:
/// tid per steg, varav i modulen (anrop inklusive värdfunktioner) och i motorn (resten).
fn runtime_steps(files: &dyn Files) -> Result<Report> {
    runtime_steps_with(files, "layer")
}

/// Samma steg med en entitet per golv- och väggruta, för jämförelsen med rutlagren.
fn runtime_steps_tile_entities(files: &dyn Files) -> Result<Report> {
    runtime_steps_with(files, "entities")
}

fn runtime_steps_with(files: &dyn Files, tiles: &str) -> Result<Report> {
    let Some(mut rt) = askr_runtime(files, tiles)? else {
        return Ok(Report::skip("game.pak saknas"));
    };
    let assets = ymer_gfx::Assets::default();
    let mut draw = Vec::new();
    rt.world_mut()
        .resource_mut::<ymer_core::Input>()
        .press("KeyD");
    let mut total = Vec::new();
    let mut module = Vec::new();
    let mut fuel = Vec::new();
    for frame in 0..RUNTIME_STEPS {
        let m0 = rt.module().module_time();
        let f0 = rt.module().fuel_spent();
        let start = std::time::Instant::now();
        rt.step(1.0 / 60.0)
            .with_context(|| format!("bildruta {frame}"))?;
        total.push(start.elapsed().as_secs_f64() * 1000.0);
        module.push((rt.module().module_time() - m0).as_secs_f64() * 1000.0);
        fuel.push(rt.module().fuel_spent() - f0);
        rt.world_mut()
            .resource_mut::<ymer_core::Input>()
            .end_frame();
        // Det som ritningen gör före varje bild (P3): transformer och ritlistan för övre skärmen.
        let start = std::time::Instant::now();
        use bevy_ecs::system::RunSystemOnce as _;
        rt.world_mut()
            .run_system_once(ymer_core::propagate_transforms)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let list = ymer_game::render::build_render_list_sized(rt.world_mut(), 400, 240, &assets);
        draw.push(start.elapsed().as_secs_f64() * 1000.0);
        std::hint::black_box(list);
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let half = RUNTIME_STEPS / 2;
    let engine: Vec<f64> = total.iter().zip(&module).map(|(t, m)| t - m).collect();
    let max = total.iter().copied().fold(0.0, f64::max);
    let fuel_tail = fuel[half..].iter().sum::<u64>() / (RUNTIME_STEPS - half) as u64;
    let systems = rt.module().description().systems.len();
    let entities = entity_count(&mut rt);
    Ok(Report {
        fuel: Some(fuel.iter().sum()),
        extra: vec![
            format!(
                "  ms/steg andra halvan {:.1} (forsta steget {max:.0})",
                mean(&total[half..])
            ),
            format!(
                "  andra halvan: modul {:.1} ms, motor {:.1} ms",
                mean(&module[half..]),
                mean(&engine[half..])
            ),
            format!(
                "  max andra halvan {:.1} ms; ritlista {:.1} ms",
                total[half..].iter().copied().fold(0.0, f64::max),
                mean(&draw[half..])
            ),
            format!("  bransle/steg andra halvan {fuel_tail}"),
            format!("  {entities} entiteter, {systems} system"),
        ],
        ..Report::pass(format!(
            "{RUNTIME_STEPS} steg, medel {:.1} ms",
            mean(&total)
        ))
    })
}

/// En zstd-ram skriven av C-zstd på skrivbordet (se testet `zstd_fixture_is_current`).
pub const ZSTD_FIXTURE: &[u8] = include_bytes!("../fixtures/scene.ron.zst");
/// Vad ramen packar upp till.
pub fn zstd_fixture_text() -> String {
    "Scene( entities: [ (name: \"vakt\", components: {}) ] )\n".repeat(200)
}

fn pak_zstd_pure(_: &dyn Files) -> Result<Report> {
    let expected = zstd_fixture_text();
    let data = ymer_pak::decompress_pure(ZSTD_FIXTURE, expected.len())?;
    ensure!(data == expected.as_bytes(), "fel innehåll efter uppackning");
    Ok(Report::pass(format!(
        "{} B -> {} B",
        ZSTD_FIXTURE.len(),
        data.len()
    )))
}

/// Öppnar `game.pak`, packar upp och kontrollerar varje fil (crc32), och tolkar den första
/// scenen med `ymer-scene`.
fn pak_game(files: &dyn Files) -> Result<Report> {
    let Some(bytes) = files.game_pak() else {
        return Ok(Report::skip("game.pak saknas"));
    };
    let size = bytes.len();
    let pak = ymer_pak::PakArchive::from_bytes(bytes)?;
    let all = pak.read_all()?;
    let total: usize = all.iter().map(|(_, b)| b.len()).sum();
    let scene = all
        .iter()
        .find(|(name, _)| name.starts_with("scenes/") && name.ends_with(".ron"));
    let scene_note = match scene {
        Some((name, bytes)) => {
            let text = std::str::from_utf8(bytes).with_context(|| format!("{name}: UTF-8"))?;
            let scene = ymer_scene::Scene::from_ron(text).with_context(|| name.clone())?;
            format!(", scen {} ent", scene.entities.len())
        }
        None => String::new(),
    };
    Ok(Report::pass(format!(
        "{} filer, {} kB->{} kB{scene_note}",
        all.len(),
        size / 1024,
        total / 1024
    )))
}

/// `ymer-mod` på plattformen: ett trasigt modpaket är ett fel, ingen panik.
fn mod_garbage_pak(_: &dyn Files) -> Result<Report> {
    match ymer_mod::ModPack::from_pak_bytes(b"inte ett pak".to_vec()) {
        Ok(_) => bail!("trasigt paket godtogs"),
        Err(err) => Ok(Report::pass(format!(
            "avvisat: {}",
            short(&err.to_string())
        ))),
    }
}

fn short(text: &str) -> String {
    text.chars().take(24).collect()
}

/// 2 500 entiteter med `Transform`, en fråga som flyttar alla.
fn ecs_2500(_: &dyn Files) -> Result<Report> {
    use bevy_ecs::prelude::*;
    use ymer_core::Transform;
    let mut world = World::new();
    for i in 0..2500 {
        world.spawn(Transform::from_xyz(i as f32, 0.0, 0.0));
    }
    let mut query = world.query::<&mut Transform>();
    for mut t in query.iter_mut(&mut world) {
        t.translation.y += 1.0;
    }
    let mut query = world.query::<&Transform>();
    let sum: f32 = query.iter(&world).map(|t| t.translation.y).sum();
    ensure!(sum == 2500.0, "summa {sum}");
    Ok(Report::pass("2500 spawn + 2 frågor"))
}

/// En liten `ymer-ui`-layout med fast textmått (ingen font laddas).
fn ui_layout(_: &dyn Files) -> Result<Report> {
    use ymer_ui::prelude::*;
    struct Mono;
    impl ymer_ui::TextMeasure for Mono {
        fn measure(&self, text: &str, size: f32) -> ymer_ui::Vec2 {
            ymer_ui::Vec2::new(text.chars().count() as f32 * size * 0.5, size)
        }
    }
    let doc = Document::new(
        Node::panel()
            .with_style(Style::stack().with_size(Size::Fill, Size::Fill))
            .with_children(vec![Node::label("Askr"), Node::button("start", "Starta")]),
    );
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 320.0,
        height: 240.0,
    };
    let laid = ymer_ui::layout(&doc, viewport, &Mono);
    let button = laid.rect("start").context("knappen saknas i layouten")?;
    ensure!(button.width > 0.0, "knappen har bredd 0");
    Ok(Report::pass(format!("{} noder", laid.nodes.len())))
}
