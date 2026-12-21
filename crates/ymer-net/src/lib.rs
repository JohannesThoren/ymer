//! Generell nätverkskod för Ymer-spel: WebSocket-klient (här) och HTTP (`http`).
//! WebSocket-klienten: binära meddelanden, icke-blockerande.
//!
//! Spelet anropar `poll()` en gång per frame. Native körs anslutningen i en
//! bakgrundstråd, på webben sköter webbläsarens egen `WebSocket` det.
//! Textramar från servern ignoreras. Inget spelspecifikt finns här.

pub mod http;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsEvent {
    Opened,
    Binary(Vec<u8>),
    Closed,
    Error(String),
}

#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
mod native;
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use native::WsClient;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::WsClient;
