//! Askr på en Nintendo 3DS.
//!
//! Övre skärmen: världen och HUD:en. Undre: menyer, väska och handlare (tryck med pennan), och
//! längst ned en rad med mätvärden. Knapparna står i `ymer_game::handheld`; START avslutar.
//!
//! - Spelet: `sdmc:/3ds/askr/game.pak` om det finns och har 3DS-filer, annars kopian som
//!   `build.rs` bäddat in.
//! - Sparfiler: `sdmc:/3ds/askr/saves/Askr/`.
//! - Logg: `sdmc:/askr-3ds.txt` (start, varningar, fel och en rad mätvärden var tionde sekund).
//!
//! Spelslingan och tvåskärmsvärden körs också på skrivbordet (Askrs `module/e2e/tests/n3ds.rs`);
//! den här filen är HID, GPU, klocka och SD-kort.

#![feature(alloc_error_hook)]

use std::alloc::Layout;
use std::io::Write as _;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use ctru::prelude::*;
use ctru::services::gfx::{Screen as _, Swap as _};
use ctru::services::gspgpu::FramebufferFormat;

#[path = "../audio.rs"]
mod audio;
#[path = "../heap.rs"]
mod heap;
#[path = "../sprite_gpu.rs"]
mod sprite_gpu;

use heap::{HEAP_NOW, HEAP_PEAK, heap_limit};
use sprite_gpu::SpriteGpu;
use ymer_core::{AssetSource, ConsoleLog, LogLevel};
use ymer_game::game_runtime::GameRuntime;
use ymer_game::handheld::{BOTTOM, Handheld, TOP, pad, plain_page};
use ymer_game::launch::LaunchArgs;
use ymer_game::platform::Platform;
use ymer_game::render::load_assets;
use ymer_game::storage::{FileStorage, Storage};
use ymer_gfx::{Assets, Backend};
use ymer_pak::PakArchive;
use ymer_pica::sprites::Sprites;
use ymer_script::WasmEngine;

/// Spelets steg per sekund: simuleringen går på en fast takt, ritningen på en fri (se `play`). 20 Hz
/// är målet; 15.0 är reserven om steget inte hinner. Ett steg är alltid exakt `STEP_DT` långt.
const STEP_HZ: f32 = 20.0;
const STEP_DT: f32 = 1.0 / STEP_HZ;
/// Rita mellan två steg (annars visas alltid senaste steget). Kostar upp till ett steg i fördröjning
/// när det går fler bilder än steg, och används därför inte när varje bild ändå har ett eget steg.
const INTERPOLATE: bool = true;
/// Så många av de senaste 16 varven måste ha haft ett steg för att bilden ska visa senaste steget
/// rakt av: då finns inga bilder mellan stegen att interpolera, och blandningen skulle bara fördröja.
const ONE_TO_ONE: u32 = 12;

const SD_PAK: &str = "sdmc:/3ds/askr/game.pak";
const SAVES: &str = "sdmc:/3ds/askr/saves";
/// Med bygge-numret i namnet: en logg från ett annat bygge kan aldrig tas för den här.
const LOG: &str = concat!("sdmc:/askr-", env!("ASKR_BUILD_STAMP"), ".txt");
/// Om `LOG` inte går att skriva (kortets rot): samma rader hit.
const LOG_FALLBACK: &str = concat!("sdmc:/3ds/askr/askr-", env!("ASKR_BUILD_STAMP"), ".txt");
/// Vilken utgåva som körs (tidpunkten då binären byggdes, `build.rs`), så att en gammal logg inte kan
/// tas för en ny: varje start skriver den på första raden.
const BUILD: &str = env!("ASKR_BUILD_STAMP");
/// En fil som bara finns i ett paket byggt för 3DS.
const MARKER: &str = "scenes/platform/3ds/run.scene";

static EMBEDDED_PAK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/game.pak"));

/// Linjärminnet (GPU:n: ramminnen, texturer 1,3 MB, hörn, kommandon); resten blir heap. Svag
/// symbol i libctru; vår definition vinner.
#[unsafe(no_mangle)]
#[used]
static mut __ctru_linear_heap_size: u32 = 12 * 1024 * 1024;

// `ymer_game::handheld::pad` är samma bitar som libctru:s.
const _: () = {
    assert!(pad::A == ctru_sys::KEY_A && pad::B == ctru_sys::KEY_B);
    assert!(pad::X == ctru_sys::KEY_X && pad::Y == ctru_sys::KEY_Y);
    assert!(pad::L == ctru_sys::KEY_L && pad::R == ctru_sys::KEY_R);
    assert!(pad::SELECT == ctru_sys::KEY_SELECT && pad::START == ctru_sys::KEY_START);
    assert!(pad::DUP == ctru_sys::KEY_DUP && pad::DDOWN == ctru_sys::KEY_DDOWN);
    assert!(pad::DLEFT == ctru_sys::KEY_DLEFT && pad::DRIGHT == ctru_sys::KEY_DRIGHT);
    assert!(pad::CPAD_UP == ctru_sys::KEY_CPAD_UP && pad::CPAD_DOWN == ctru_sys::KEY_CPAD_DOWN);
    assert!(pad::CPAD_LEFT == ctru_sys::KEY_CPAD_LEFT);
    assert!(pad::CPAD_RIGHT == ctru_sys::KEY_CPAD_RIGHT);
    assert!(pad::TOUCH == ctru_sys::KEY_TOUCH);
};

// ------------------------------------------------------------------- loggen

/// Det senaste felet när en loggrad inte gick att skriva (visas på skärmen), och hur många rader
/// som skrevs. `Mutex` i stället för `thread_local`: loggaren anropas från flera ställen.
static LOG_STATE: Mutex<(Option<String>, u32)> = Mutex::new((None, 0));

fn try_append(path: &str, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{text}")?;
    file.flush()
}

/// Lägger till rader i loggfilen (`LOG`, annars `LOG_FALLBACK`); ett kort som inte går att skriva
/// stoppar inget, men felet sparas och visas i statusraden (`log_problem`).
fn append_log(text: &str) {
    let result = try_append(LOG, text).or_else(|first| {
        try_append(LOG_FALLBACK, text).map_err(|second| {
            std::io::Error::other(format!("{LOG}: {first}; {LOG_FALLBACK}: {second}"))
        })
    });
    if let Ok(mut state) = LOG_STATE.lock() {
        match result {
            Ok(()) => {
                state.0 = None;
                state.1 += 1;
            }
            Err(err) => state.0 = Some(err.to_string()),
        }
    }
}

/// Felet från senaste loggskrivningen, om den misslyckades.
fn log_problem() -> Option<String> {
    LOG_STATE.lock().ok().and_then(|s| s.0.clone())
}

/// Varningar och fel ur motorn till filen. Samma rad två gånger i följd skrivs en gång, och efter
/// `LIMIT` rader blir det tyst: en varning per bildruta skulle annars skriva på kortet hela tiden.
struct FileLog(Mutex<(String, u32)>);

const LIMIT: u32 = 300;
/// Högst så många varv-rader (långa varv) per start.
const LONG_LAPS: u32 = 200;

static LOGGER: FileLog = FileLog(Mutex::new((String::new(), 0)));

impl FileLog {
    fn line(&self, line: String) {
        let Ok(mut state) = self.0.lock() else { return };
        if state.0 == line || state.1 >= LIMIT {
            return;
        }
        state.1 += 1;
        append_log(&line);
        if state.1 == LIMIT {
            append_log("(fler rader skrivs inte)");
        }
        state.0 = line;
    }
}

impl log::Log for FileLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.line(format!(
                "{} {}: {}",
                record.level(),
                record.target(),
                record.args()
            ));
        }
    }
    fn flush(&self) {}
}

// --------------------------------------------------------------------- felen

fn kb(bytes: usize) -> usize {
    bytes / 1024
}

fn heap_line() -> String {
    format!(
        "heap nu {} kB topp {} kB grans {} kB",
        kb(HEAP_NOW.load(Ordering::Relaxed)),
        kb(HEAP_PEAK.load(Ordering::Relaxed)),
        kb(heap_limit())
    )
}

/// Skriver felet i loggen och på övre skärmen och väntar på START. Fungerar också när GPU:n
/// ritade nyss: libctru:s konsol tar över skärmen.
fn show_fatal(title: &str, detail: &str) {
    append_log(&format!("FEL {title}: {detail}\n{}", heap_line()));
    // SAFETY: gfx startades av `main`; null ger libctru:s egen standardkonsol.
    unsafe {
        ctru_sys::consoleInit(ctru_sys::GFX_TOP, std::ptr::null_mut());
    }
    println!("\x1b[31mAskr: {title}\x1b[0m\n");
    println!("{detail}\n");
    println!("{}", heap_line());
    println!("\nLoggen: {LOG}");
    println!("START avslutar");
    heap::wait_for_start();
}

fn on_alloc_error(layout: Layout) {
    show_fatal("minnet tog slut", &format!("{} byte", layout.size()));
    std::process::exit(1);
}

fn on_panic(info: &std::panic::PanicHookInfo) {
    show_fatal("internt fel (panik)", &info.to_string());
    std::process::exit(1);
}

// ------------------------------------------------------------------- starten

/// Paketet på kortet, annars det inbäddade, och en rad om vilket det blev.
fn open_pak() -> Result<(PakArchive, String)> {
    if let Ok(bytes) = std::fs::read(SD_PAK) {
        let size = kb(bytes.len());
        match PakArchive::from_bytes(bytes) {
            Ok(pak) if pak.exists(MARKER) => {
                return Ok((pak, format!("game.pak: SD-kortet, {size} kB")));
            }
            Ok(_) => log::warn!("{SD_PAK} saknar 3DS-filer (gammalt?); det inbaddade anvands"),
            Err(err) => log::warn!("{SD_PAK}: {err:#}; det inbaddade anvands"),
        }
    }
    if EMBEDDED_PAK.is_empty() {
        bail!("inget spel: lagg game.pak i {SD_PAK}");
    }
    let pak = PakArchive::from_bytes(EMBEDDED_PAK.to_vec()).context("det inbaddade paketet")?;
    if !pak.exists(MARKER) {
        bail!("det inbaddade paketet saknar 3DS-filer ({MARKER})");
    }
    let size = kb(EMBEDDED_PAK.len());
    Ok((pak, format!("game.pak: inbaddat, {size} kB")))
}

/// Skriver, skriver över, läser och tar bort en fil, så att ett kort som inte går att spara på
/// syns direkt och inte när en run är slut.
fn check_storage(storage: &mut FileStorage) -> Result<()> {
    const KEY: &str = "skrivprov";
    for value in [&b"ett"[..], b"tva"] {
        storage.write(KEY, value)?;
        let read = storage.read(KEY)?;
        if read.as_deref() != Some(value) {
            bail!("läste {read:?} i stället för {value:?}");
        }
    }
    storage.remove(KEY)?;
    Ok(())
}

struct Loaded {
    rt: GameRuntime,
    sprites: Sprites,
    assets: Assets,
    host: Handheld,
}

fn load() -> Result<Loaded> {
    let start = Instant::now();
    let say = |text: &str| {
        let line = format!("{:5.1} s  {text}", start.elapsed().as_secs_f32());
        println!("{line}");
        append_log(&line);
    };
    let (pak, which) = open_pak()?;
    say(&which);

    let mut rt = GameRuntime::load_for_platform(
        Arc::new(pak),
        &[],
        WasmEngine::WasmiLazy,
        Platform::Nintendo3ds,
    )
    .context("spelet gick inte att ladda")?;
    say("spelmodulen laddad");
    let mut launch = LaunchArgs::default();
    launch.set("tiles", "layer")?;
    rt.set_launch_args(launch);

    let mut storage = FileStorage::for_game(SAVES, &rt.manifest().name)?;
    match check_storage(&mut storage) {
        Ok(()) => say("sparfiler: skriv och las OK"),
        Err(err) => say(&format!("\x1b[31msparfiler FEL\x1b[0m: {err:#}")),
    }
    rt.set_storage(Box::new(storage));

    let mut sprites = Sprites::default();
    // Textur 0 är den vita.
    sprites.add_texture(&[255; 8 * 8 * 4], 8, 8, "vit");
    let assets = load_assets(&mut sprites, rt.source().as_ref());
    let mut host = Handheld::new(&mut rt, &mut sprites, &assets).context("grafiken")?;
    host.idle = Some(plain_page(
        "Askr",
        &[
            "Styrkors eller cirkelplatta: gå",
            "A B X Y: förmåga 1 2 3 4",
            "R: väska   L: stäng   SELECT: butik",
            "START: avsluta",
        ],
        &[("bag:toggle", "Väska")],
    ));
    host.title = Some(plain_page("Askr", &["Tryck på den undre skärmen"], &[]));
    say(&format!(
        "bilder laddade, {} kB texturer",
        kb(sprites.texture_bytes())
    ));

    // Första steget översätter modulens kod och bygger menyn.
    host.input(&mut rt, 0, None);
    host.step(&mut rt, 1.0 / 30.0).context("forsta steget")?;
    say("forsta steget klart");
    Ok(Loaded {
        rt,
        sprites,
        assets,
        host,
    })
}

// ------------------------------------------------------------------ mätningen

/// Summor sedan senaste raden, i millisekunder.
#[derive(Default)]
struct Meter {
    /// Varv i slingan (bilder) och steg; fler bilder än steg när ritningen har egen takt.
    frames: u32,
    steps: u32,
    step: f64,
    module: f64,
    worst: f64,
    draw: f64,
    draw_worst: f64,
    show: f64,
    show_worst: f64,
    /// Hela varvet, längsta.
    frame_worst: f64,
    /// Texturuppladdningar (sidor) och gränssnittsbyten (bunt + GPU-minne).
    uploads: u32,
    ui_sets: u32,
}

impl Meter {
    fn add_frame(&mut self, draw: Duration, show: Duration, whole: Duration) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        self.frames += 1;
        self.draw += ms(draw);
        self.draw_worst = self.draw_worst.max(ms(draw));
        self.show += ms(show);
        self.show_worst = self.show_worst.max(ms(show));
        self.frame_worst = self.frame_worst.max(ms(whole));
    }

    fn add_step(&mut self, step: Duration, module: Duration) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        self.steps += 1;
        self.step += ms(step);
        self.module += ms(module);
        self.worst = self.worst.max(ms(step));
    }

    fn mean(&self, sum: f64, n: u32) -> f64 {
        sum / f64::from(n.max(1))
    }

    /// Raden på skärmen.
    fn short(&self, seconds: f64) -> String {
        format!(
            "steg {:.0} ms ({:.0}+{:.0})  rit {:.0}  fps {:.0}  sim {:.0}  heap {:.1} MB",
            self.mean(self.step, self.steps),
            self.mean(self.module, self.steps),
            self.mean(self.step - self.module, self.steps),
            self.mean(self.draw, self.frames),
            f64::from(self.frames) / seconds,
            f64::from(self.steps) / seconds,
            HEAP_NOW.load(Ordering::Relaxed) as f64 / 1048576.0
        )
    }

    /// Raden i loggen.
    fn long(&self, seconds: f64, scene: &str, runs: (usize, usize)) -> String {
        // SAFETY: läser bara citro3d:s mätvärde för förra bilden.
        let gpu = unsafe { citro3d_sys::C3D_GetDrawingTime() };
        format!(
            "{scene}: fps {:.1}  sim {:.1}  steg {:.1} ms (modul {:.1} motor {:.1} max {:.0})  \
             ritlista {:.1} (max {:.0})  visa+vanta {:.1} (max {:.0})  gpu {gpu:.1}  \
             varv max {:.0}  uppladdn {} ui-byten {}  anrop {}+{}  {}",
            f64::from(self.frames) / seconds,
            f64::from(self.steps) / seconds,
            self.mean(self.step, self.steps),
            self.mean(self.module, self.steps),
            self.mean(self.step - self.module, self.steps),
            self.worst,
            self.mean(self.draw, self.frames),
            self.draw_worst,
            self.mean(self.show, self.frames),
            self.show_worst,
            self.frame_worst,
            self.uploads,
            self.ui_sets,
            runs.0,
            runs.1,
            heap_line()
        )
    }
}

/// Modulens och motorns varningar och fel i spelets konsol sedan sist, till loggfilen.
fn drain_console(rt: &mut GameRuntime) {
    let mut console = rt.world_mut().resource_mut::<ConsoleLog>();
    if console.is_empty() {
        return;
    }
    for entry in console.entries().filter(|e| e.level >= LogLevel::Warn) {
        LOGGER.line(format!(
            "{:?} {}: {}",
            entry.level, entry.source, entry.message
        ));
    }
    console.clear();
}

// -------------------------------------------------------------------- slingan

fn play(gfx: &Gfx, hid: &mut Hid, apt: &Apt, ndsp: Option<&ctru::services::ndsp::Ndsp>, game: &mut Loaded) -> Result<()> {
    let Loaded {
        rt,
        sprites,
        assets,
        host,
    } = game;
    let mut gpu = SpriteGpu::new(gfx)?;
    append_log("GPU:n startad");
    let mut sound = ndsp.and_then(audio::Audio::new);
    append_log(if sound.is_some() { "ljud: DSP igang" } else { "ljud: ingen DSP (dspfirm.cdc saknas?)" });
    append_log(&format!(
        "slinga: steg {STEP_HZ} Hz fast, ritning fri, interpolering {INTERPOLATE}"
    ));

    let mut status = String::from("startar");
    let (mut short, mut long) = (Meter::default(), Meter::default());
    let (mut short_since, mut long_since) = (Instant::now(), Instant::now());
    let mut last = Instant::now();
    // Tid som hunnit gå utöver de steg som körts. Börjar på ett helt steg: första varvet stegar.
    let mut owed = STEP_DT;
    // Vad en bild (ritlista, uppladdning och visning) kostar, glidande medel i sekunder.
    let mut frame_cost = 0.012f32;
    // En bit per varv, senaste i bit 0: 1 om varvet hade ett steg.
    let mut recent: u32 = 0xffff;
    // Rader om långa varv har egen gräns: varningar från motorn ska inte dränka dem.
    let mut long_laps = 0u32;
    let mut runs = (0, 0);
    while apt.main_loop() {
        let lap = Instant::now();
        hid.scan_input();
        // Ett tryck som både började och slutade sedan förra avläsningen syns inte; det som
        // började räknas även om det redan släppts.
        let keys = (hid.keys_held() | hid.keys_down()).bits();
        if keys & pad::START != 0 {
            break;
        }
        let touch = (keys & pad::TOUCH != 0).then(|| {
            let (x, y) = hid.touch_position();
            [f32::from(x), f32::from(y)]
        });
        host.input(rt, keys, touch);
        match &mut sound {
            Some(sound) => sound.pump(rt),
            None => audio::drain(rt),
        }

        // Simuleringen går på fast takt: ett steg på `STEP_DT` var 50:e ms (STEP_HZ), hur många
        // bilder som än ritas däremellan. Hinner inte steget med går spelet i slowmotion i stället
        // för att hoppa: högst ett steg per varv och högst ett steg på efterkälken.
        owed += (lap - last).as_secs_f32().min(0.25);
        last = lap;
        let stepped = owed + 0.5 * frame_cost >= STEP_DT;
        let mut step_ms = 0.0;
        if stepped {
            let before = rt.module().module_time();
            let start = Instant::now();
            host.step(rt, STEP_DT).context("spelsteget")?;
            let step = start.elapsed();
            let module = rt.module().module_time() - before;
            step_ms = step.as_secs_f64() * 1000.0;
            drain_console(rt);
            owed = (owed - STEP_DT).min(STEP_DT);
            short.add_step(step, module);
            long.add_step(step, module);
        }
        recent = (recent << 1 | u32::from(stepped)) & 0xffff;
        let alpha = if !INTERPOLATE || recent.count_ones() >= ONE_TO_ONE {
            1.0
        } else {
            // Där bilden visas: efter ritningen, som tar `frame_cost`.
            ((owed + frame_cost) / STEP_DT).clamp(0.0, 1.0)
        };

        let start = Instant::now();
        host.draw_at(rt, sprites, assets, &status, alpha);
        let (top, bottom) = host.lists();
        // Världen räknas om varje bild; gränssnittet bara när dess lista bytts.
        let world = [
            (sprites.batch_world(top, TOP.0, TOP.1), top.clear_color),
            (sprites.batch_world(bottom, BOTTOM.0, BOTTOM.1), bottom.clear_color),
        ];
        runs = (world[0].0.runs.len(), world[1].0.runs.len());
        for (i, (list, (w, h))) in [(top, TOP), (bottom, BOTTOM)].into_iter().enumerate() {
            let stamp = host.ui_stamp(i);
            if !gpu.ui_current(i, stamp) {
                gpu.set_ui(i, stamp, sprites.batch_ui(&list.ui_items, w, h))?;
                short.ui_sets += 1;
                long.ui_sets += 1;
            }
        }
        let upload_start = Instant::now();
        let uploaded = gpu.upload(sprites)? as u32;
        let upload_ms = upload_start.elapsed().as_secs_f64() * 1000.0;
        short.uploads += uploaded;
        long.uploads += uploaded;
        let draw = start.elapsed();
        let start = Instant::now();
        gpu.draw(world)?;
        let show = start.elapsed();
        frame_cost += ((draw + show).as_secs_f32() - frame_cost) * 0.2;

        let whole = lap.elapsed();
        // Hackar: ett varv som tog över 120 ms får en rad med vad tiden gick till.
        if whole.as_millis() > 120 && long_laps < LONG_LAPS {
            long_laps += 1;
            append_log(&format!(
                "varv {:.0} ms ({}): steg {step_ms:.0}  ritlista {:.0} (varav uppladdning {upload_ms:.0}, {uploaded} sidor)  visa {:.0}",
                whole.as_secs_f64() * 1000.0,
                rt.current_scene(),
                draw.as_secs_f64() * 1000.0,
                show.as_secs_f64() * 1000.0,
            ));
            if long_laps == LONG_LAPS {
                append_log("(fler varv-rader skrivs inte)");
            }
        }
        short.add_frame(draw, show, whole);
        long.add_frame(draw, show, whole);
        let seconds = short_since.elapsed().as_secs_f64();
        if seconds >= 1.0 {
            status = short.short(seconds);
            if let Some(err) = log_problem() {
                status = format!("LOGG FEL {err}");
            }
            short = Meter::default();
            short_since = Instant::now();
        }
        let seconds = long_since.elapsed().as_secs_f64();
        if seconds >= 10.0 {
            append_log(&long.long(seconds, &rt.current_scene(), runs));
            long = Meter::default();
            long_since = Instant::now();
        }
    }
    // Det som mättes sedan sista raden (HOME eller START mitt i en period) skrivs också.
    let seconds = long_since.elapsed().as_secs_f64();
    if seconds >= 2.0 {
        append_log(&long.long(seconds, &rt.current_scene(), runs));
    }
    Ok(())
}

fn main() {
    append_log(&format!("\n=== askr-3ds start (bygge {BUILD}) ==="));
    let gfx = Gfx::new().expect("ingen GFX");
    let mut hid = Hid::new().expect("ingen HID");
    let apt = Apt::new().expect("ingen APT");
    std::alloc::set_alloc_error_hook(on_alloc_error);
    std::panic::set_hook(Box::new(on_panic));
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    match log_problem() {
        None => println!("Logg: {LOG} (bygge {BUILD})"),
        Some(err) => println!("\x1b[31mLOGGEN GAR INTE ATT SKRIVA\x1b[0m\n{err}"),
    }

    // DSP:n öppnas efter loggstarten, så att en krasch här syns i loggen. Saknas firmware
    // (dspfirm.cdc) körs spelet utan ljud.
    append_log("ljud: oppnar DSP");
    let ndsp = ctru::services::ndsp::Ndsp::new().ok().map(|mut n| {
        n.set_output_mode(ctru::services::ndsp::OutputMode::Stereo);
        n
    });
    append_log(if ndsp.is_some() { "ljud: DSP oppnad" } else { "ljud: DSP gick inte att oppna" });

    let loaded = {
        let _console = Console::new(gfx.top_screen.borrow_mut());
        println!("Askr for Nintendo 3DS\n\nLaddar, det tar nagra sekunder ...\n");
        load()
    };
    let result = loaded.and_then(|mut game| {
        // Konsolen ställde om skärmen till RGB565 utan dubbelbuffring.
        {
            let mut top = gfx.top_screen.borrow_mut();
            top.set_framebuffer_format(FramebufferFormat::Bgr8);
            top.set_double_buffering(true);
            top.swap_buffers();
        }
        gfx.wait_for_vblank();
        play(&gfx, &mut hid, &apt, ndsp.as_ref(), &mut game)
    });
    match result {
        Ok(()) => append_log("avslutat med START eller HOME"),
        Err(err) => show_fatal("spelet stannade", &format!("{err:#}")),
    }
}
