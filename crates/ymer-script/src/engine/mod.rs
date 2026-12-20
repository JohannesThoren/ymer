//! Gräns mot wasm-motorn. Inga motortyper lämnar den här modulen.
//!
//! Två motorer bakom samma [`Guest`]: `wasmtime` (native, JIT; funktionen `wasmtime`) och
//! `wasmi` (ren Rust-tolk för plattformar utan JIT, t.ex. 3DS; funktionen `wasmi`). Deras
//! värdfunktioner är samma källkod (`host_fns.rs`).

use anyhow::Result;

use crate::host::HostApi;
use crate::module::LogMessage;

/// Det modulen behöver av en wasm-motor. Varje anrop får en egen bränslebudget.
pub(crate) trait Guest {
    fn abi_version(&mut self) -> Result<u32>;
    fn alloc(&mut self, len: u32) -> Result<u32>;
    fn dealloc(&mut self, ptr: u32, len: u32) -> Result<()>;
    fn describe(&mut self) -> Result<u64>;
    fn run_system(&mut self, id: u32, dt: f32, ptr: u32, len: u32) -> Result<u64>;
    /// Finns den valfria exporten `ymer_ui`?
    fn has_ui(&self) -> bool;
    /// Anropar `ymer_ui`. Får bara anropas när `has_ui` är sant.
    fn run_ui(&mut self, dt: f32, ptr: u32, len: u32) -> Result<u64>;
    /// Finns den valfria exporten `ymer_spawned` (E-8)?
    fn has_spawned(&self) -> bool;
    /// Anropar `ymer_spawned(token, entity)`. Får bara anropas när `has_spawned` är sant.
    fn spawned(&mut self, token: u32, entity: u32) -> Result<()>;
    fn write_memory(&mut self, ptr: u32, data: &[u8]) -> Result<()>;
    fn read_memory(&mut self, ptr: u32, len: u32) -> Result<Vec<u8>>;
    fn take_logs(&mut self) -> Vec<LogMessage>;
    fn set_host(&mut self, host: Box<dyn HostApi>);
    /// Bränsle som modulen förbrukat sedan den laddades (ungefär antal wasm-instruktioner,
    /// plus kopieringsavgifterna i värdfunktionerna). Motorerna mäter inte exakt lika.
    fn fuel_spent(&self) -> u64;
}

#[cfg(feature = "wasmtime")]
mod wasmtime_guest;
#[cfg(feature = "wasmtime")]
pub(crate) use wasmtime_guest::WasmtimeGuest;

#[cfg(feature = "wasmi")]
mod wasmi_guest;
#[cfg(feature = "wasmi")]
pub(crate) use wasmi_guest::WasmiGuest;
