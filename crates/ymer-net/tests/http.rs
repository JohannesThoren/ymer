//! `ymer_net::http` mot en riktig lokal TCP-server (native).
#![cfg(not(target_arch = "wasm32"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use ymer_net::http::{HttpRequest, HttpResponse, Pending, send};

/// Svarar på en enda förfrågan och skickar tillbaka vad den fick som rå text.
fn serve_once(
    status_line: &'static str,
    body: &'static str,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = stream.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).to_string();
            if let Some(split) = text.find("\r\n\r\n") {
                let len = text[..split]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if got.len() >= split + 4 + len {
                    break;
                }
            }
        }
        write!(
            stream,
            "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8_lossy(&got).to_string()
    });
    (url, handle)
}

fn wait(mut pending: Pending) -> Result<HttpResponse, ymer_net::http::HttpError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(result) = pending.poll() {
            return result;
        }
        assert!(Instant::now() < deadline, "svaret kom aldrig");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn post_json_sends_body_and_headers_and_returns_status_and_body() {
    let (url, server) = serve_once("200 OK", r#"{"token":"t"}"#);
    let req = HttpRequest::post_json(&format!("{url}/api/login"), r#"{"a":1}"#)
        .header("Authorization", "Bearer x");
    let resp = wait(send(req)).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, br#"{"token":"t"}"#);
    let seen = server.join().unwrap();
    assert!(seen.starts_with("POST /api/login HTTP/1.1"), "{seen}");
    assert!(
        seen.to_ascii_lowercase()
            .contains("authorization: bearer x"),
        "{seen}"
    );
    assert!(
        seen.to_ascii_lowercase()
            .contains("content-type: application/json"),
        "{seen}"
    );
    assert!(seen.ends_with(r#"{"a":1}"#), "{seen}");
}

#[test]
fn an_error_status_is_a_response_not_a_transport_error() {
    let (url, server) = serve_once("401 Unauthorized", "nej");
    let resp = wait(send(HttpRequest::get(&format!("{url}/api/me")))).unwrap();
    assert_eq!(resp.status, 401);
    assert_eq!(resp.body, b"nej");
    server.join().unwrap();
}

#[test]
fn an_unreachable_server_is_a_transport_error() {
    // Port 1 på localhost lyssnas aldrig på.
    let err = wait(send(HttpRequest::get("http://127.0.0.1:1/"))).unwrap_err();
    assert!(!err.0.is_empty());
}

#[test]
fn poll_is_none_after_the_result_was_taken() {
    let (url, server) = serve_once("200 OK", "ok");
    let mut pending = send(HttpRequest::get(&url));
    let deadline = Instant::now() + Duration::from_secs(10);
    while pending.poll().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(pending.poll().is_none());
    server.join().unwrap();
}
