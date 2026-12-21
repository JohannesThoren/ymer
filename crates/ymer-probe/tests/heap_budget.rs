//! Minnesbudgeten för 3DS-testbänken, mätt på skrivbordet: inget fall (utom minnesproven själva)
//! får ta mer än `BUDGET` heap åt gången. En gammal 3DS har ca 28 MB heap med libctrus standard
//! (testbänken ger sig själv mer, se `3ds/src/bin/ymer-testbed.rs`); iteration 2 föll på en enda
//! reservation på 64 MiB när inspelningen packades upp.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use ymer_probe::{Files, Verdict, cases, run_case};

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static LARGEST: AtomicUsize = AtomicUsize::new(0);

fn add(n: usize) {
    let now = NOW.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(now, Ordering::Relaxed);
    LARGEST.fetch_max(n, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            NOW.fetch_sub(l.size(), Ordering::Relaxed);
            add(n);
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Topp-heap per fall, över vad som redan var allokerat.
const BUDGET: usize = 16 * 1024 * 1024;
/// Största enskilda allokering.
const LARGEST_BLOCK: usize = 8 * 1024 * 1024;

struct Desk;

fn read(var: &str, default: &str) -> Option<Vec<u8>> {
    std::fs::read(std::env::var(var).unwrap_or_else(|_| default.to_string())).ok()
}

impl Files for Desk {
    fn askr_wasm(&self) -> Option<Vec<u8>> {
        read(
            "YMER_PROBE_WASM",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/wasm32-unknown-unknown/release/askr_module.wasm"
            ),
        )
    }
    fn game_pak(&self) -> Option<Vec<u8>> {
        read(
            "YMER_PROBE_PAK",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/tmp/askr-e9/flyttad/game.pak"
            ),
        )
    }
    fn askr_trace(&self) -> Option<Vec<u8>> {
        read(
            "YMER_PROBE_TRACE",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/tmp/askr-trace/askr-100.trace.zst"
            ),
        )
    }
}

#[test]
fn every_case_fits_the_console_heap() {
    let mut over = Vec::new();
    for case in cases().iter().filter(|c| !c.name.starts_with("minne")) {
        let base = NOW.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        LARGEST.store(0, Ordering::Relaxed);
        let report = run_case(case, &Desk);
        let peak = PEAK.load(Ordering::Relaxed) - base;
        let largest = LARGEST.load(Ordering::Relaxed);
        println!(
            "{:<28} {:?} topp {} kB, största {} kB",
            case.name,
            report.verdict,
            peak / 1024,
            largest / 1024
        );
        assert_ne!(
            report.verdict,
            Verdict::Fail,
            "{}: {}",
            case.name,
            report.detail
        );
        if peak > BUDGET || largest > LARGEST_BLOCK {
            over.push(format!("{}: topp {peak}, största {largest}", case.name));
        }
    }
    assert!(over.is_empty(), "över budget: {over:#?}");
}
