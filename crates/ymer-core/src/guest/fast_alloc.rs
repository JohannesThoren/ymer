//! En snabb allokerare för spelmoduler (P5b, 3DS).
//!
//! Ett system allokerar och frigör tiotals små block per anrop (radmängder, listor, strängar). På
//! en tolk kostade standardallokeraren (dlmalloc) ungefär en fjärdedel av modulens tid. Här är ett
//! block en post i en fri lista per storleksklass: att ta och lämna är några instruktioner.
//!
//! Modulen väljer den själv:
//!
//! ```ignore
//! #[cfg(target_arch = "wasm32")]
//! #[global_allocator]
//! static ALLOC: ymer_core::guest::FastAlloc = ymer_core::guest::FastAlloc::new();
//! ```
//!
//! Priset är minne: ett block avrundas uppåt till sin klass, och en klass minne går inte tillbaka
//! till andra klasser. Större block än [`MAX`] går till systemets allokerare som vanligt.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;

/// Största block som ligger i en klass.
const MAX: usize = 16 * 1024;
/// Klass 0-15: 16, 32, ... 256 byte. Klass 16-21: 512, 1024, ... 16 384.
const CLASSES: usize = 22;
const ALIGN: usize = 16;
/// Så mycket hämtas åt gången från systemets allokerare.
const CHUNK: usize = 64 * 1024;

fn class_of(size: usize) -> usize {
    if size <= 256 {
        size.saturating_sub(1) / 16
    } else {
        // 257..=512 -> 16, 513..=1024 -> 17, ...
        16 + (usize::BITS - 1 - (size - 1).leading_zeros()) as usize - 8
    }
}

fn class_size(class: usize) -> usize {
    if class < 16 {
        16 * (class + 1)
    } else {
        512 << (class - 16)
    }
}

struct State {
    /// Första fria blocket per klass; ett fritt block börjar med pekaren till nästa.
    free: [*mut u8; CLASSES],
    /// Den del av senaste hämtningen som inte delats ut.
    at: *mut u8,
    left: usize,
}

/// Se modulens text. Bara för en tråd: `wasm32-unknown-unknown` utan trådar, som spelmoduler är.
pub struct FastAlloc(UnsafeCell<State>);

// SAFETY: en wasm-modul utan `atomics` har en enda tråd, så inget delas. På andra mål finns ingen
// `Sync`, och då går den inte att lägga i en `static`.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
unsafe impl Sync for FastAlloc {}

impl FastAlloc {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> FastAlloc {
        FastAlloc(UnsafeCell::new(State {
            free: [null_mut(); CLASSES],
            at: null_mut(),
            left: 0,
        }))
    }
}

fn small(layout: &Layout) -> bool {
    layout.size() <= MAX && layout.align() <= ALIGN
}

impl State {
    /// Ett nytt block ur den senaste hämtningen, eller ur en ny. Resten av en gammal hämtning som
    /// inte räcker lämnas (högst ett block av den största klassen per 64 kB).
    #[cold]
    unsafe fn carve(&mut self, size: usize) -> *mut u8 {
        if self.left < size {
            // SAFETY: storleken är inte noll och justeringen är en tvåpotens.
            let chunk = unsafe { System.alloc(Layout::from_size_align_unchecked(CHUNK, ALIGN)) };
            if chunk.is_null() {
                return null_mut();
            }
            self.at = chunk;
            self.left = CHUNK;
        }
        let block = self.at;
        // SAFETY: `size <= left`, så pekaren stannar i (eller precis efter) hämtningen.
        self.at = unsafe { block.add(size) };
        self.left -= size;
        block
    }
}

// SAFETY: ett block delas ut en gång tills det lämnas tillbaka, har minst den begärda storleken
// (`class_size(class_of(n)) >= n`) och 16 bytes justering (hämtningen är justerad och alla
// klasstorlekar är multiplar av 16). Samma `Layout` ger samma väg vid `alloc` och `dealloc`.
unsafe impl GlobalAlloc for FastAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !small(&layout) {
            return unsafe { System.alloc(layout) };
        }
        let state = unsafe { &mut *self.0.get() };
        let class = class_of(layout.size());
        let head = state.free[class];
        if head.is_null() {
            return unsafe { state.carve(class_size(class)) };
        }
        state.free[class] = unsafe { *(head as *mut *mut u8) };
        head
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !small(&layout) {
            return unsafe { System.dealloc(ptr, layout) };
        }
        let state = unsafe { &mut *self.0.get() };
        let class = class_of(layout.size());
        unsafe { *(ptr as *mut *mut u8) = state.free[class] };
        state.free[class] = ptr;
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        match (small(&layout), small(&new)) {
            (false, false) => return unsafe { System.realloc(ptr, layout, new_size) },
            // Blocket räcker redan: en växande lista kopieras bara när den byter klass.
            (true, true) if class_of(layout.size()) == class_of(new_size) => return ptr,
            _ => {}
        }
        unsafe {
            let to = self.alloc(new);
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(ptr, to, layout.size().min(new_size));
                self.dealloc(ptr, layout);
            }
            to
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_fits_its_class_and_not_the_one_below() {
        for size in 1..=MAX {
            let class = class_of(size);
            assert!(class < CLASSES);
            assert!(class_size(class) >= size, "{size}");
            assert!(class == 0 || class_size(class - 1) < size, "{size}");
        }
        assert_eq!(class_of(MAX), CLASSES - 1);
    }

    /// Slumpade allokeringar, ändringar och frigöranden mot en facit-lista: inget block överlappar
    /// ett annat (varje byte behåller sitt mönster) och justeringen stämmer.
    #[test]
    fn blocks_never_overlap() {
        let heap = FastAlloc::new();
        let mut live: Vec<(*mut u8, Layout, u8)> = Vec::new();
        let mut seed = 7u32;
        let mut rand = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let check = |p: *mut u8, len: usize, tag: u8| unsafe {
            assert!(std::slice::from_raw_parts(p, len).iter().all(|b| *b == tag));
        };
        for round in 0..20_000 {
            let tag = round as u8;
            let size = match rand(10) {
                0 => 1 + rand(3 * MAX),
                1..=3 => 1 + rand(2048),
                _ => 1 + rand(300),
            };
            match rand(3) {
                0 if !live.is_empty() => {
                    let (p, layout, tag) = live.swap_remove(rand(live.len()));
                    check(p, layout.size(), tag);
                    unsafe { heap.dealloc(p, layout) };
                }
                1 if !live.is_empty() => {
                    let i = rand(live.len());
                    let (p, layout, old) = live[i];
                    let q = unsafe { heap.realloc(p, layout, size) };
                    check(q, size.min(layout.size()), old);
                    unsafe { q.write_bytes(tag, size) };
                    let layout = Layout::from_size_align(size, layout.align()).unwrap();
                    live[i] = (q, layout, tag);
                }
                _ => {
                    let layout = Layout::from_size_align(size, 1 << rand(7)).unwrap();
                    let p = unsafe { heap.alloc(layout) };
                    assert_eq!(p as usize % layout.align(), 0);
                    unsafe { p.write_bytes(tag, size) };
                    live.push((p, layout, tag));
                }
            }
        }
        for (p, layout, tag) in live {
            check(p, layout.size(), tag);
            unsafe { heap.dealloc(p, layout) };
        }
    }

    #[test]
    fn a_freed_block_is_reused_and_zeroed_memory_is_zero() {
        let heap = FastAlloc::new();
        let layout = Layout::from_size_align(40, 8).unwrap();
        unsafe {
            let a = heap.alloc(layout);
            a.write_bytes(0xff, 40);
            heap.dealloc(a, layout);
            let b = heap.alloc_zeroed(layout);
            assert_eq!(a, b);
            assert!(std::slice::from_raw_parts(b, 40).iter().all(|x| *x == 0));
            heap.dealloc(b, layout);
        }
    }
}
