//! Kör spelmoduler: Rust kompilerad till `wasm32`, laddad av runtimen.
//!
//! Värdsidan av modul-ABI v1 och v2 (se `docs/abi.md`). Wasm-motorn ligger bakom
//! egenskapen [`engine::Guest`], så att wasmtime kan bytas mot t.ex. wasmi utan att
//! det publika API:t ändras.

pub mod description;
mod engine;
pub mod engine_components;
pub mod host;
pub mod module;
pub mod rows;

pub use description::{
    ComponentDesc, Description, FieldDesc, FieldType, QueryDesc, Scalar, SystemDesc,
};
pub use engine_components::{ENGINE_COMPONENT_FLAG, engine_component_index, engine_components};
pub use host::{
    HostApi, MAX_ASSET_PATH_BYTES, MAX_LAUNCH_KEY_BYTES, PLATFORM_NATIVE, PLATFORM_UNKNOWN,
    PLATFORM_WEB, SCENE_STORAGE_PREFIX, ScenePath, StorageFault, valid_asset_path,
    valid_launch_key, valid_storage_key,
};
pub use module::{Command, GameModule, Limits, LogMessage, SystemOutput, UiInput, encode_ui_input};
