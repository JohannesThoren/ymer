//! Ymers testbänk för Nintendo 3DS.
//!
//! Undre skärmen är en meny: tryck på ett test (eller välj med upp/ned och A) för att köra det.
//! X kör alla, START avslutar. Övre skärmen visar telemetri (bildfrekvens, heap, fritt
//! appminne) hela tiden, och detaljerna för det senaste testet. Varje körning läggs till i
//! `sdmc:/ymer-testbed.txt`.
//!
//! Testerna själva ligger i `ymer-probe` (rot-workspacen) och körs likadant på skrivbordet med
//! `cargo test -p ymer-probe`. Här mäts tid och minne runt varje anrop.
//!
//! Indata: `sdmc:/3ds/askr/askr_module.wasm` och `sdmc:/3ds/askr/game.pak` vinner om de finns;
//! annars används kopiorna som `build.rs` bäddat in.

#![feature(alloc_error_hook)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ctru::os::MemRegion;
use ctru::prelude::*;
use ymer_probe::{Files, Report, Verdict, cases, run_case};

// ------------------------------------------------------------ räknande allokator

/// Räknar heapen: nuvarande och högsta antal byte. Wasm-modulens linjära minne ligger i heapen
/// (wasmi allokerar det med `Vec`), så det syns här också; fallet rapporterar det separat.
struct Counting;

static HEAP_NOW: AtomicUsize = AtomicUsize::new(0);
static HEAP_PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(bytes: usize) {
    let now = HEAP_NOW.fetch_add(bytes, Ordering::Relaxed) + bytes;
    HEAP_PEAK.fetch_max(now, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        HEAP_NOW.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            HEAP_NOW.fetch_sub(layout.size(), Ordering::Relaxed);
            add(new_size);
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

// ------------------------------------------------------------------- minnet

/// libctru delar appminnet mellan heapen (malloc, alltså allt i Rust) och linjärminnet (GPU,
/// ramminnen) vid start: utan inställning hälften var, linjärt högst 32 MiB, vilket på en gammal
/// 3DS ger ca 28 MB heap. Testbänken ritar bara text (ramminnena är ca 1,5 MB), så linjärminnet
/// sätts till 8 MiB och heapen får resten. (Svag symbol i libctru; vår definition vinner.)
#[unsafe(no_mangle)]
#[used]
static mut __ctru_linear_heap_size: u32 = 8 * 1024 * 1024;

unsafe extern "C" {
    /// Heapens storlek, satt av libctru vid start.
    static __ctru_heap_size: u32;
}

fn heap_limit() -> usize {
    // SAFETY: skrivs bara av libctru före `main`.
    unsafe { __ctru_heap_size as usize }
}

fn linear_size() -> usize {
    // SAFETY: som ovan; läses bara.
    unsafe { (&raw const __ctru_linear_heap_size).read() as usize }
}

/// Fallet som körs just nu (för felmeddelandet om minnet tar slut).
static CURRENT: std::sync::Mutex<&'static str> = std::sync::Mutex::new("-");

/// Ett misslyckat `alloc` ger annars bara "memory allocation of N bytes failed" och en krasch.
/// Här skrivs storleken, fallet och heapen ut på skärmen och i rapporten, och programmet väntar
/// på START så att texten hinner läsas. (Kroken får inte återvända; efter den avbryts processen.)
fn on_alloc_error(layout: Layout) {
    let case = CURRENT.lock().map(|c| *c).unwrap_or("?");
    let lines = [
        String::new(),
        format!("OOM i \"{case}\": {} byte (align {})", layout.size(), layout.align()),
        format!(
            "heap nu {} topp {} grans {}",
            kb(HEAP_NOW.load(Ordering::Relaxed)),
            kb(HEAP_PEAK.load(Ordering::Relaxed)),
            kb(heap_limit())
        ),
        "START avslutar".to_string(),
    ];
    for line in &lines {
        println!("\x1b[31m{line}\x1b[0m");
    }
    let _ = append_report(&lines);
    // Väntar på START utan ctru-rs-objekten (de ägs av main).
    loop {
        unsafe {
            ctru_sys::hidScanInput();
            if ctru_sys::hidKeysDown() & ctru_sys::KEY_START != 0 {
                break;
            }
            ctru_sys::gspWaitForEvent(ctru_sys::GSPGPU_EVENT_VBlank0, true);
        }
    }
    std::process::exit(1);
}

// --------------------------------------------------------------------- indata

const SD_WASM: &str = "sdmc:/3ds/askr/askr_module.wasm";
const SD_PAK: &str = "sdmc:/3ds/askr/game.pak";
const SD_TRACE: &str = "sdmc:/3ds/askr/askr-100.trace.zst";
const REPORT: &str = "sdmc:/ymer-testbed.txt";

static EMBEDDED_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/askr_module.wasm"));
static EMBEDDED_PAK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/game.pak"));
static EMBEDDED_TRACE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/askr-100.trace.zst"));

struct Console3ds;

/// SD-kortet om filen finns där, annars den inbäddade kopian (tom = saknas).
fn sd_or_embedded(path: &str, embedded: &[u8]) -> Option<Vec<u8>> {
    std::fs::read(path)
        .ok()
        .or_else(|| (!embedded.is_empty()).then(|| embedded.to_vec()))
}

fn source_note(path: &str, embedded: &[u8]) -> &'static str {
    if std::fs::metadata(path).is_ok() {
        "SD"
    } else if embedded.is_empty() {
        "saknas"
    } else {
        "inbaddad"
    }
}

impl Files for Console3ds {
    fn askr_wasm(&self) -> Option<Vec<u8>> {
        sd_or_embedded(SD_WASM, EMBEDDED_WASM)
    }
    fn game_pak(&self) -> Option<Vec<u8>> {
        sd_or_embedded(SD_PAK, EMBEDDED_PAK)
    }
    fn askr_trace(&self) -> Option<Vec<u8>> {
        sd_or_embedded(SD_TRACE, EMBEDDED_TRACE)
    }
}

// ------------------------------------------------------------------- körningar

/// Resultatet av en körning, med testbänkens egna mätningar.
struct Run {
    report: Report,
    ms: f64,
    heap_before: usize,
    heap_after: usize,
    heap_peak: usize,
}

fn run(index: usize) -> Run {
    let all = cases();
    let case = &all[index];
    if let Ok(mut current) = CURRENT.lock() {
        *current = case.name;
    }
    let heap_before = HEAP_NOW.load(Ordering::Relaxed);
    // Toppen räknas per körning.
    HEAP_PEAK.store(heap_before, Ordering::Relaxed);
    let start = Instant::now();
    let report = run_case(case, &Console3ds);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    Run {
        report,
        ms,
        heap_before,
        heap_after: HEAP_NOW.load(Ordering::Relaxed),
        heap_peak: HEAP_PEAK.load(Ordering::Relaxed),
    }
}

fn verdict_word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Pass => "PASS",
        Verdict::Fail => "FAIL",
        Verdict::Skip => "SKIP",
    }
}

fn kb(bytes: usize) -> String {
    format!("{} kB", bytes / 1024)
}

/// Raderna som visas på övre skärmen och skrivs till rapporten.
fn describe(name: &str, run: &Run) -> Vec<String> {
    let r = &run.report;
    let mut lines = vec![
        format!("{name}: {} {:.1} ms", verdict_word(&r.verdict), run.ms),
        format!("  {}", r.detail),
        format!(
            "  heap fore {} efter {} topp {}",
            kb(run.heap_before),
            kb(run.heap_after),
            kb(run.heap_peak)
        ),
    ];
    if let Some(fuel) = r.fuel {
        let secs = run.ms / 1000.0;
        let mips = if secs > 0.0 { fuel as f64 / secs / 1e6 } else { 0.0 };
        lines.push(format!("  bransle {fuel} = {mips:.2} M instr/s"));
    }
    if let Some(calls) = r.host_calls {
        let secs = run.ms / 1000.0;
        let per = if secs > 0.0 { calls as f64 / secs } else { 0.0 };
        lines.push(format!("  vardanrop {calls} = {per:.0} /s"));
    }
    if let Some(linear) = r.linear_bytes {
        lines.push(format!("  linjart minne {}", kb(linear)));
    }
    lines.extend(r.extra.iter().cloned());
    lines
}

/// Lägger till rader i rapportfilen; ett fel visas men stoppar inget.
fn append_report(lines: &[String]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(REPORT)
        .map_err(|e| format!("{REPORT}: {e}"))?;
    for line in lines {
        writeln!(file, "{line}").map_err(|e| format!("{REPORT}: {e}"))?;
    }
    Ok(())
}

// ----------------------------------------------------------------------- skärm

/// Undre skärmen: 40 x 30 tecken. Rad 0-1 rubrik, testen från rad 2, en rad per test.
const MENU_TOP: u16 = 2;
const COLS: usize = 40;

fn draw_menu(selected: usize, results: &[Option<(Verdict, f64)>]) {
    let mut out = String::new();
    out.push_str("\x1b[2J\x1b[0;0H");
    out.push_str("Ymer testbank  A/tryck=kor  X=alla\n");
    out.push_str("START=avsluta\n");
    for (i, case) in cases().iter().enumerate() {
        let mark = if i == selected { '>' } else { ' ' };
        let status = match &results[i] {
            None => "      ".to_string(),
            Some((v, ms)) => format!("{} {:>5.0}", verdict_word(v), ms),
        };
        let name: String = case.name.chars().take(COLS - 14).collect();
        // Färg: grönt PASS, rött FAIL, gult SKIP.
        let color = match &results[i] {
            Some((Verdict::Pass, _)) => "\x1b[32m",
            Some((Verdict::Fail, _)) => "\x1b[31m",
            Some((Verdict::Skip, _)) => "\x1b[33m",
            None => "\x1b[0m",
        };
        let _ = writeln!(
            out,
            "{mark}{color}{name:<w$}{status}\x1b[0m",
            w = COLS - 13
        );
    }
    print!("{out}");
}

/// Övre skärmen: 50 x 30 tecken. Rad 0-3 telemetri (skrivs om varje sekund), sedan detaljer.
fn draw_telemetry(fps: f32) {
    let heap = HEAP_NOW.load(Ordering::Relaxed);
    print!(
        "\x1b[0;0H\x1b[KYmer testbed  fps {fps:>5.1}  app {}\n\x1b[Kheap {} av {}  linjart {}\n",
        kb(MemRegion::Application.size()),
        kb(heap),
        kb(heap_limit()),
        kb(linear_size())
    );
}

fn draw_details(lines: &[String], footer: &str) {
    let mut out = String::from("\x1b[3;0H\x1b[J");
    for line in lines.iter().take(24) {
        let line: String = line.chars().take(50).collect();
        let _ = writeln!(out, "{line}");
    }
    let _ = write!(out, "\x1b[28;0H{footer}");
    print!("{out}");
}

fn main() {
    std::alloc::set_alloc_error_hook(on_alloc_error);
    let gfx = Gfx::new().expect("ingen GFX");
    let mut hid = Hid::new().expect("ingen HID");
    let apt = Apt::new().expect("ingen APT");
    let top = Console::new(gfx.top_screen.borrow_mut());
    let bottom = Console::new(gfx.bottom_screen.borrow_mut());

    let count = cases().len();
    let mut results: Vec<Option<(Verdict, f64)>> = vec![None; count];
    let mut selected = 0usize;

    let intro = vec![
        format!(
            "askr_module.wasm: {}",
            source_note(SD_WASM, EMBEDDED_WASM)
        ),
        format!("game.pak: {}", source_note(SD_PAK, EMBEDDED_PAK)),
        format!(
            "inspelning: {}",
            source_note(SD_TRACE, EMBEDDED_TRACE)
        ),
        format!("rapport: {REPORT}"),
        String::new(),
        "Tryck pa ett test pa undre skarmen.".to_string(),
    ];
    let _ = append_report(&[String::new(), "=== ymer-testbed start ===".to_string()]);

    top.select();
    draw_telemetry(0.0);
    draw_details(&intro, "");
    bottom.select();
    draw_menu(selected, &results);

    let mut frames = 0u32;
    let mut second = Instant::now();
    let mut touching = false;

    while apt.main_loop() {
        hid.scan_input();
        let down = hid.keys_down();
        if down.contains(KeyPad::START) {
            break;
        }

        let mut to_run: Vec<usize> = Vec::new();
        if down.contains(KeyPad::DPAD_DOWN) {
            selected = (selected + 1) % count;
            bottom.select();
            draw_menu(selected, &results);
        }
        if down.contains(KeyPad::DPAD_UP) {
            selected = (selected + count - 1) % count;
            bottom.select();
            draw_menu(selected, &results);
        }
        if down.contains(KeyPad::A) {
            to_run.push(selected);
        }
        if down.contains(KeyPad::X) {
            to_run.extend(0..count);
        }
        // Tryck: en rad är 8 pixlar hög. Bara början av ett tryck räknas.
        let held = hid.keys_held().contains(KeyPad::TOUCH);
        if held && !touching {
            let (_, y) = hid.touch_position();
            let row = y / 8;
            if row >= MENU_TOP && usize::from(row - MENU_TOP) < count {
                selected = usize::from(row - MENU_TOP);
                to_run.push(selected);
            }
        }
        touching = held;

        if !to_run.is_empty() {
            let mut all_lines = Vec::new();
            for index in to_run {
                top.select();
                draw_details(&[format!("kor {} ...", cases()[index].name)], "");
                gfx.wait_for_vblank();
                let outcome = run(index);
                results[index] = Some((outcome.report.verdict.clone(), outcome.ms));
                let lines = describe(cases()[index].name, &outcome);
                all_lines.extend(lines);
                bottom.select();
                draw_menu(selected, &results);
            }
            let footer = match append_report(&all_lines) {
                Ok(()) => format!("sparat i {REPORT}"),
                Err(e) => format!("rapportfel: {e}"),
            };
            top.select();
            draw_details(&all_lines, &footer);
            // Tiden som gick åt till testerna räknas inte som bildrutor.
            frames = 0;
            second = Instant::now();
        }

        frames += 1;
        let elapsed = second.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            top.select();
            draw_telemetry(frames as f32 / elapsed);
            frames = 0;
            second = Instant::now();
        }

        gfx.wait_for_vblank();
    }
}
