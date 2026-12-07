//! Kör spelmoduler: Rust kompilerad till `wasm32`, laddad av runtimen.
//!
//! Värdsidan av modul-ABI v1 (se `docs/abi.md`). Wasm-motorn ligger bakom
//! egenskapen [`engine::Guest`], så att wasmtime kan bytas mot t.ex. wasmi utan att
//! det publika API:t ändras.

pub mod description;
mod engine;
pub mod module;
pub mod rows;

pub use description::{ComponentDesc, Description, FieldDesc, FieldType, Scalar, SystemDesc};
pub use module::{Command, GameModule, Limits, LogMessage, SystemOutput};
