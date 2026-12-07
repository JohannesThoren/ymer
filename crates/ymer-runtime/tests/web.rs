//! Webbdelarna som går att köra i Node. IndexedDB och filväljaren finns inte där och prövas
//! bara i en riktig webbläsare (se docs/building.md).
#![cfg(target_arch = "wasm32")]

use wasm_bindgen_test::*;
use ymer_runtime::mod_store::WebModEvent;
use ymer_runtime::web_mods::WebInbox;

#[wasm_bindgen_test]
fn inbox_collects_events_in_order() {
    let inbox = WebInbox::default();
    let shared = inbox.clone();
    inbox.push(WebModEvent::StoreFailed("a".into()));
    shared.push(WebModEvent::Unavailable("b".into()));
    assert_eq!(
        inbox.drain(),
        vec![
            WebModEvent::StoreFailed("a".into()),
            WebModEvent::Unavailable("b".into())
        ]
    );
    assert!(shared.drain().is_empty(), "töms av drain");
}
