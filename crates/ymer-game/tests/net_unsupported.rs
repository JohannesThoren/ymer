//! Utan `native-net` (3DS): nätet finns men svarar "stöds inte", och ABI:t är oförändrat
//! (ett handtag som blir `NET_ERROR`, en förfrågan som misslyckas).

use ymer_game::net::{NetBackend, NetEvent, UnsupportedNet};
use ymer_net::http::HttpRequest;

#[test]
fn a_connection_fails_at_once_with_a_reason() {
    let mut net = UnsupportedNet;
    let mut conn = net.connect("ws://127.0.0.1:8787");
    let events = conn.poll();
    assert!(
        matches!(events.as_slice(), [NetEvent::Error(why)] if why.contains("stöds inte")),
        "{events:?}"
    );
}

#[test]
fn a_request_fails_at_once_with_a_reason() {
    let mut net = UnsupportedNet;
    let mut pending = net.http(HttpRequest::get("http://127.0.0.1:8080/"));
    match pending.poll() {
        Some(Err(why)) => assert!(why.contains("stöds inte"), "{why}"),
        other => panic!("väntade ett fel, fick {other:?}"),
    }
}
