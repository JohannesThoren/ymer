//! Det `ymer-testbed` och `askr-3ds` delar: heapen räknad, och väntan på START när något gått fel.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Räknar heapen: nuvarande och högsta antal byte. Wasm-modulens linjära minne ligger i heapen
/// (wasmi allokerar det med `Vec`), så det syns här också; fallet rapporterar det separat.
struct Counting;

pub static HEAP_NOW: AtomicUsize = AtomicUsize::new(0);
pub static HEAP_PEAK: AtomicUsize = AtomicUsize::new(0);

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

unsafe extern "C" {
    /// Heapens storlek, satt av libctru vid start.
    static __ctru_heap_size: u32;
}

pub fn heap_limit() -> usize {
    // SAFETY: skrivs bara av libctru före `main`.
    unsafe { __ctru_heap_size as usize }
}

/// Väntar på START utan ctru-rs-objekten (de ägs av `main`, eller finns inte längre). HOME och
/// locket fungerar som vanligt.
pub fn wait_for_start() {
    // SAFETY: tjänsterna startades av `main` och stängs först när processen slutar.
    unsafe {
        while ctru_sys::aptMainLoop() {
            ctru_sys::hidScanInput();
            if ctru_sys::hidKeysDown() & ctru_sys::KEY_START != 0 {
                break;
            }
            ctru_sys::gspWaitForEvent(ctru_sys::GSPGPU_EVENT_VBlank0, true);
        }
    }
}
