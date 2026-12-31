//! `GameRuntime` utan fönster, GPU eller native nät.
//!
//! Spelets kärna: ECS-världen, scenladdning, spelmodulens ABI (via `ymer-script`, wasmtime eller
//! wasmi), systemkörning, modulens UI-träd och bygget av en [`ymer_gfx::RenderList`]. Inget här
//! beror på wgpu, winit, `ymer-render` eller env_logger, så kraten bygger för skrivbordet och för
//! Nintendo 3DS. `ymer-runtime` (fönstret och runnern) är ett skal ovanpå och återexporterar
//! modulerna under sina gamla sökvägar (`ymer_runtime::game_runtime::GameRuntime` osv.).
//!
//! Cargo-funktioner: `wasmtime`, `wasmi` (motorn), `native-net` (riktigt nät över `ymer-net`;
//! utan den svarar nätet "stöds inte", se [`net::UnsupportedNet`]), `native-zstd` (C-zstd för
//! `.pak`). Skrivbordet: alla (standard). 3DS: `default-features = false, features = ["wasmi"]`.

pub mod audio;
pub mod collision;
pub mod doc;
pub mod font;
mod game_render;
pub mod game_runtime;
pub mod game_ui;
pub mod handheld;
pub mod launch;
pub mod manifest;
pub mod mods;
pub mod net;
pub mod platform;
pub mod render;
pub mod storage;
pub mod ui_backend;
