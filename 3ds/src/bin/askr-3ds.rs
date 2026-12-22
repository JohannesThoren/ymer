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

const SD_PAK: &str = "sdmc:/3ds/askr/game.pak";
const SAVES: &str = "sdmc:/3ds/askr/saves";
const LOG: &str = "sdmc:/askr-3ds.txt";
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

/// Lägger till rader i loggfilen; ett kort som inte går att skriva stoppar inget.
fn append_log(text: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(LOG)
    {
        let _ = writeln!(file, "{text}");
    }
}

/// Varningar och fel ur motorn till filen. Samma rad två gånger i följd skrivs en gång, och efter
/// `LIMIT` rader blir det tyst: en varning per bildruta skulle annars skriva på kortet hela tiden.
struct FileLog(Mutex<(String, u32)>);

const LIMIT: u32 = 300;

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
    frames: u32,
    step: f64,
    module: f64,
    worst: f64,
    draw: f64,
    show: f64,
}

impl Meter {
    fn add(&mut self, step: Duration, module: Duration, draw: Duration, show: Duration) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        self.frames += 1;
        self.step += ms(step);
        self.module += ms(module);
        self.worst = self.worst.max(ms(step));
        self.draw += ms(draw);
        self.show += ms(show);
    }

    fn mean(&self, sum: f64) -> f64 {
        sum / f64::from(self.frames.max(1))
    }

    /// Raden på skärmen.
    fn short(&self, seconds: f64) -> String {
        format!(
            "steg {:.0} ms ({:.0}+{:.0})  rit {:.0}  fps {:.0}  heap {:.1} MB",
            self.mean(self.step),
            self.mean(self.module),
            self.mean(self.step - self.module),
            self.mean(self.draw),
            f64::from(self.frames) / seconds,
            HEAP_NOW.load(Ordering::Relaxed) as f64 / 1048576.0
        )
    }

    /// Raden i loggen.
    fn long(&self, seconds: f64, scene: &str, runs: (usize, usize)) -> String {
        // SAFETY: läser bara citro3d:s mätvärde för förra bilden.
        let gpu = unsafe { citro3d_sys::C3D_GetDrawingTime() };
        format!(
            "{scene}: fps {:.1}  steg {:.1} ms (modul {:.1} motor {:.1} max {:.0})  \
             ritlista {:.1}  visa+vanta {:.1}  gpu {gpu:.1}  anrop {}+{}  {}",
            f64::from(self.frames) / seconds,
            self.mean(self.step),
            self.mean(self.module),
            self.mean(self.step - self.module),
            self.worst,
            self.mean(self.draw),
            self.mean(self.show),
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

fn play(gfx: &Gfx, hid: &mut Hid, apt: &Apt, game: &mut Loaded) -> Result<()> {
    let Loaded {
        rt,
        sprites,
        assets,
        host,
    } = game;
    let mut gpu = SpriteGpu::new(gfx)?;
    append_log("GPU:n startad");

    let mut status = String::from("startar");
    let (mut short, mut long) = (Meter::default(), Meter::default());
    let (mut short_since, mut long_since) = (Instant::now(), Instant::now());
    let mut last = Instant::now();
    while apt.main_loop() {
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

        // Ett steg per bild, så långt som bilden tog. Efter en lång väntan (nivåbygge, locket
        // stängt) hoppar spelet inte: högst en tiondel åt gången.
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().clamp(0.001, 0.1);
        last = now;
        let module = rt.module().module_time();
        host.step(rt, dt).context("spelsteget")?;
        let step = now.elapsed();
        let module = rt.module().module_time() - module;
        drain_console(rt);

        let start = Instant::now();
        let (top, bottom) = host.draw(rt, sprites, assets, &status);
        let batches = [
            (sprites.batch(top, TOP.0, TOP.1), top.clear_color),
            (
                sprites.batch(bottom, BOTTOM.0, BOTTOM.1),
                bottom.clear_color,
            ),
        ];
        let runs = (batches[0].0.runs.len(), batches[1].0.runs.len());
        gpu.upload(sprites)?;
        let draw = start.elapsed();
        let start = Instant::now();
        gpu.draw(batches)?;
        let show = start.elapsed();

        short.add(step, module, draw, show);
        long.add(step, module, draw, show);
        let seconds = short_since.elapsed().as_secs_f64();
        if seconds >= 1.0 {
            status = short.short(seconds);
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
    Ok(())
}

fn main() {
    let gfx = Gfx::new().expect("ingen GFX");
    let mut hid = Hid::new().expect("ingen HID");
    let apt = Apt::new().expect("ingen APT");
    std::alloc::set_alloc_error_hook(on_alloc_error);
    std::panic::set_hook(Box::new(on_panic));
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    append_log("\n=== askr-3ds start ===");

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
        play(&gfx, &mut hid, &apt, &mut game)
    });
    match result {
        Ok(()) => append_log("avslutat med START eller HOME"),
        Err(err) => show_fatal("spelet stannade", &format!("{err:#}")),
    }
}
