//! Grundtyper som resten av motorn delar: tid, matte, transformer, kamera.
//! Beror på bevy_ecs för att kunna derive:a Component/Resource, men vet
//! ingenting om GPU eller fönster.
//!
//! Funktionen `engine` (på som standard) ger allt ovan. En spelmodul som bara
//! behöver gästhjälpkoden (`guest`) slår av standardfunktionerna:
//! `ymer-core = { ..., default-features = false, features = ["guest"] }`.
//! Då dras varken bevy_ecs eller wasm-bindgen in i modulen, och den får bara
//! importerna i `ymer` (docs/abi.md).

#[cfg(feature = "engine")]
mod engine;
pub mod keys;
#[cfg(feature = "engine")]
pub use engine::*;
#[cfg(feature = "guest")]
pub mod guest;
#[cfg(feature = "engine")]
pub mod physics;
