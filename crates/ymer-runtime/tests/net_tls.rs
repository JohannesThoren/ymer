//! Runnerns nät (ymer-net via ymer-runtime) kan prata https:// och wss://.
//!
//! Testet behöver inget certifikat: en lokal TCP-server tar emot anslutningen
//! och kontrollerar att det första klienten skickar är ett TLS-handslag
//! (posttyp 0x16). Utan TLS i bygget avbryter klienten direkt med "TLS
//! support not compiled in"/"no TLS backend" och ansluter aldrig.
#![cfg(not(target_arch = "wasm32"))]

use std::io::Read;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use ymer_net::http::{HttpRequest, send};
use ymer_net::{WsClient, WsEvent};

/// Väntar på en anslutning och returnerar dess första byte.
fn first_byte(listener: &TcpListener, mut on_wait: impl FnMut()) -> Option<u8> {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        on_wait();
        match listener.accept() {
            Ok((mut s, _)) => {
                s.set_nonblocking(false).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut b = [0u8; 1];
                return match s.read(&mut b) {
                    Ok(1) => Some(b[0]),
                    _ => None,
                };
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

#[test]
fn wss_url_starts_a_tls_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("wss://{}/", listener.local_addr().unwrap());
    let ws = WsClient::connect(&url);
    let mut errors = Vec::new();
    let got = first_byte(&listener, || {
        for e in ws.poll() {
            if let WsEvent::Error(msg) = e {
                errors.push(msg);
            }
        }
    });
    assert_eq!(
        got,
        Some(0x16),
        "wss:// gav inget TLS-handslag; fel från klienten: {errors:?}"
    );
}

#[test]
fn https_url_starts_a_tls_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/", listener.local_addr().unwrap());
    let mut pending = send(HttpRequest::get(&url));
    let mut result = None;
    let got = first_byte(&listener, || {
        if result.is_none() {
            result = pending.poll();
        }
    });
    assert_eq!(
        got,
        Some(0x16),
        "https:// gav inget TLS-handslag; klientens svar: {:?}",
        result.map(|r| r.map(|_| ()).map_err(|e| format!("{e:?}")))
    );
}
