//! Kör spelmoduler: Rust kompilerad till `wasm32`, laddad av runtimen.
//!
//! Värdsidan av modul-ABI v1 och v2 (se `docs/abi.md`). Wasm-motorn ligger bakom
//! egenskapen `engine::Guest`, med två implementationer: wasmtime (funktionen `wasmtime`,
//! standard) och wasmi (funktionen `wasmi`, ren Rust, för 3DS). Se [`WasmEngine`].

pub mod description;
mod engine;
pub mod engine_components;
pub mod host;
pub mod module;
pub mod rows;
pub mod trace;

pub use description::{
    ComponentDesc, Description, FieldDesc, FieldType, QueryDesc, Scalar, SystemDesc,
};
pub use engine_components::{
    ENGINE_COMPONENT_FLAG, engine_component_index, engine_components, engine_components_for,
};
pub use host::{
    AUDIO_CHANNELS, CONTACT_DOWN, CONTACT_LEFT, CONTACT_RIGHT, CONTACT_UP, EMPTY_MODS_DIGEST,
    HostApi, HttpCall, MAX_ASSET_PATH_BYTES, MAX_HTTP_BODY_BYTES, MAX_HTTP_HEADERS_BYTES,
    MAX_HTTP_METHOD_BYTES, MAX_HTTP_REQUESTS, MAX_HTTP_RESPONSE_BYTES, MAX_LAUNCH_KEY_BYTES,
    MAX_MOD_ID_BYTES, MAX_NET_FRAME_BYTES, MAX_NET_HANDLES, MAX_NET_QUEUE_FRAMES, MAX_URL_BYTES,
    NET_CLOSED, NET_CONNECTING, NET_ERROR, NET_OPEN, NET_UNKNOWN, PLATFORM_3DS, PLATFORM_NATIVE,
    PLATFORM_UNKNOWN, PLATFORM_WEB, RayHit, SCENE_STORAGE_PREFIX, ScenePath, StorageFault,
    url_scheme, valid_asset_path, valid_launch_key, valid_mod_id, valid_storage_key,
};
pub use module::{
    Command, GameModule, Limits, LogMessage, SystemOutput, UiInput, WasmEngine, encode_ui_input,
};
