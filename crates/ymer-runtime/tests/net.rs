//! E-11 and E-12 behind the host imports: `NetHub` (handles, limits, scheme list) over the
//! in-memory `LoopbackNet` and the native backend (`NativeNet`, over `ymer-net`).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use ymer_runtime::net::{HttpResponse, LoopbackNet, NativeNet, NetHub};
use ymer_script::{
    HttpCall, MAX_NET_FRAME_BYTES, MAX_NET_HANDLES, NET_CLOSED, NET_CONNECTING, NET_ERROR, NET_OPEN,
};

const URL: &str = "ws://relay.test/room";

fn hub(net: &LoopbackNet, schemes: &[&str]) -> NetHub {
    NetHub::new(
        Box::new(net.clone()),
        schemes.iter().map(|s| s.to_string()).collect(),
    )
}

#[test]
fn frames_flow_both_ways_over_the_loopback() {
    let net = LoopbackNet::new();
    net.listen(URL);
    let mut hub = hub(&net, &["ws"]);
    let h = hub.connect(URL);
    assert_ne!(h, 0);
    assert_eq!(hub.state(h), NET_CONNECTING);
    assert_eq!(
        hub.send(h, b"early"),
        0,
        "frames sent while connecting are queued"
    );
    hub.pump();
    assert_eq!(hub.state(h), NET_OPEN);
    let peer = net.accept(URL).expect("the server side of the connection");
    assert_eq!(peer.recv().as_deref(), Some(&b"early"[..]));
    peer.send(b"pong");
    assert_eq!(
        hub.peek(h),
        Ok(None),
        "frames arrive when the hub is pumped"
    );
    hub.pump();
    assert_eq!(hub.peek(h), Ok(Some(4)));
    assert_eq!(hub.pop(h).as_deref(), Some(&b"pong"[..]));
    assert_eq!(hub.peek(h), Ok(None));
    hub.close(h);
    assert!(peer.is_closed());
    assert_eq!(hub.state(h), NET_CLOSED, "a closed handle is unknown");
}

#[test]
fn only_listed_websocket_schemes_connect() {
    let net = LoopbackNet::new();
    net.listen(URL);
    assert_eq!(
        hub(&net, &[]).connect(URL),
        0,
        "no net in game.ron: no network"
    );
    assert_eq!(hub(&net, &["wss"]).connect(URL), 0);
    assert_eq!(
        hub(&net, &["http", "https"]).connect("http://relay.test/x"),
        0
    );
    assert_ne!(hub(&net, &["ws"]).connect("WS://relay.test/room"), 0);
    assert_eq!(hub(&net, &["ws"]).connect("not a url"), 0);
}

#[test]
fn at_most_four_handles_and_handles_are_not_reused() {
    let net = LoopbackNet::new();
    net.listen(URL);
    let mut hub = hub(&net, &["ws"]);
    let handles: Vec<u32> = (0..MAX_NET_HANDLES).map(|_| hub.connect(URL)).collect();
    assert!(handles.iter().all(|h| *h != 0), "{handles:?}");
    assert_eq!(hub.connect(URL), 0, "a fifth handle");
    hub.close(handles[0]);
    let again = hub.connect(URL);
    assert!(again != 0 && !handles.contains(&again), "{again}");
}

#[test]
fn a_refused_connection_is_an_error() {
    let net = LoopbackNet::new();
    let mut hub = hub(&net, &["ws"]);
    let h = hub.connect("ws://nobody.test/");
    assert_ne!(h, 0, "the failure comes later, as on a real network");
    hub.pump();
    assert_eq!(hub.state(h), NET_ERROR);
    assert_eq!(hub.send(h, b"x"), -6, "not open");
}

#[test]
fn queues_are_limited() {
    let net = LoopbackNet::new();
    net.listen(URL);
    let mut hub = hub(&net, &["ws"]);
    let h = hub.connect(URL);
    for i in 0..256 {
        assert_eq!(hub.send(h, b"x"), 0, "frame {i}");
    }
    assert_eq!(hub.send(h, b"x"), -5, "the send queue is full");
    hub.pump();
    let peer = net.accept(URL).unwrap();
    let mut got = 0;
    while peer.recv().is_some() {
        got += 1;
    }
    assert_eq!(got, 256);
    // The module does not read: frame 257 breaks the connection, the first 256 stay readable.
    for _ in 0..257 {
        peer.send(b"y");
    }
    hub.pump();
    assert_eq!(hub.state(h), NET_ERROR);
    assert!(peer.is_closed(), "the hub closed the connection");
    let mut read = 0;
    while hub.pop(h).is_some() {
        read += 1;
    }
    assert_eq!(read, 256);
}

#[test]
fn an_oversized_frame_from_the_server_is_an_error() {
    let net = LoopbackNet::new();
    net.listen(URL);
    let mut hub = hub(&net, &["ws"]);
    let h = hub.connect(URL);
    hub.pump();
    let peer = net.accept(URL).unwrap();
    peer.send(&vec![0; MAX_NET_FRAME_BYTES]);
    hub.pump();
    assert_eq!(hub.state(h), NET_OPEN, "exactly 64 KiB is fine");
    peer.send(&vec![0; MAX_NET_FRAME_BYTES + 1]);
    hub.pump();
    assert_eq!(hub.state(h), NET_ERROR);
    assert_eq!(hub.peek(h), Ok(Some(MAX_NET_FRAME_BYTES)));
}

#[test]
fn the_server_closing_leaves_frames_readable() {
    let net = LoopbackNet::new();
    net.listen(URL);
    let mut hub = hub(&net, &["ws"]);
    let h = hub.connect(URL);
    hub.pump();
    let peer = net.accept(URL).unwrap();
    peer.send(b"bye");
    peer.close();
    hub.pump();
    assert_eq!(hub.state(h), NET_CLOSED);
    assert_eq!(hub.pop(h).as_deref(), Some(&b"bye"[..]));
    assert_eq!(hub.send(h, b"x"), -6);
    assert_eq!(hub.peek(99), Err(-3));
    assert_eq!(hub.send(99, b"x"), -3);
}

fn call(method: &str, url: &str, body: &[u8]) -> HttpCall {
    HttpCall {
        method: method.into(),
        url: url.into(),
        headers: vec![("X-Test".into(), "1".into())],
        body: body.to_vec(),
    }
}

fn status_and_body(blob: &[u8]) -> (u32, Vec<u8>) {
    (
        u32::from_le_bytes(blob[..4].try_into().unwrap()),
        blob[4..].to_vec(),
    )
}

#[test]
fn http_round_trip_over_the_loopback() {
    let net = LoopbackNet::new();
    net.serve_http(|req| {
        let mut body = format!("{} {} {:?} ", req.method, req.url, req.headers).into_bytes();
        body.extend_from_slice(&req.body);
        Ok(HttpResponse { status: 201, body })
    });
    let mut hub = hub(&net, &["http"]);
    let id = hub.http_start(call("POST", "http://api.test/x", b"hej"));
    assert_ne!(id, 0);
    assert_eq!(hub.http_peek(id), Ok(None), "pending until pumped");
    hub.pump();
    let size = hub.http_peek(id).unwrap().unwrap();
    let blob = hub.http_take(id).unwrap();
    assert_eq!(blob.len(), size);
    let (status, body) = status_and_body(&blob);
    assert_eq!(status, 201);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        r#"POST http://api.test/x [("X-Test", "1")] hej"#
    );
    assert_eq!(hub.http_peek(id), Err(-3), "a taken response is gone");
}

#[test]
fn http_limits_failures_and_schemes() {
    let net = LoopbackNet::new();
    let mut hub = hub(&net, &["https"]);
    assert_eq!(
        hub.http_start(call("GET", "http://api.test/", b"")),
        0,
        "http not listed"
    );
    assert_eq!(
        hub.http_start(call("GET", "wss://api.test/", b"")),
        0,
        "not an http scheme"
    );
    let ids: Vec<u32> = (0..4)
        .map(|_| hub.http_start(call("GET", "https://api.test/", b"")))
        .collect();
    assert!(ids.iter().all(|i| *i != 0));
    assert_eq!(
        hub.http_start(call("GET", "https://api.test/", b"")),
        0,
        "a fifth request"
    );
    hub.http_cancel(ids[0]);
    assert_eq!(hub.http_peek(ids[0]), Err(-3));
    // No handler on the loopback: every request fails, once.
    hub.pump();
    assert_eq!(hub.http_peek(ids[1]), Err(-7));
    assert_eq!(hub.http_peek(ids[1]), Err(-3), "a failed request is freed");

    net.serve_http(|_| {
        Ok(HttpResponse {
            status: 200,
            body: vec![0; ymer_script::MAX_HTTP_RESPONSE_BYTES + 1],
        })
    });
    let big = hub.http_start(call("GET", "https://api.test/big", b""));
    assert_ne!(big, 0);
    hub.pump();
    assert_eq!(hub.http_peek(big), Err(-7), "a response over 1 MiB fails");
}

/// One HTTP request against a local TCP server; returns the URL and what the server read.
fn serve_once(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/score", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        while !String::from_utf8_lossy(&got).contains("\r\n\r\nping") {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "the client closed early");
            got.extend_from_slice(&buf[..n]);
        }
        write!(
            stream,
            "HTTP/1.1 202 Accepted\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8_lossy(&got).to_string()
    });
    (url, handle)
}

fn pump_until(hub: &mut NetHub, mut done: impl FnMut(&mut NetHub) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(hub) {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(5));
        hub.pump();
    }
}

#[test]
fn native_http_round_trip_against_a_local_server() {
    let (url, server) = serve_once("pong");
    let mut hub = NetHub::new(Box::new(NativeNet), vec!["http".into()]);
    let id = hub.http_start(call("PUT", &url, b"ping"));
    assert_ne!(id, 0);
    pump_until(&mut hub, |h| h.http_peek(id) != Ok(None));
    let (status, body) = status_and_body(&hub.http_take(id).unwrap());
    assert_eq!((status, body.as_slice()), (202, &b"pong"[..]));
    let request = server.join().unwrap();
    assert!(request.starts_with("PUT /score HTTP/1.1"), "{request}");
    assert!(
        request.to_ascii_lowercase().contains("x-test: 1"),
        "{request}"
    );
}

#[test]
fn native_websocket_to_a_closed_port_is_an_error() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut hub = NetHub::new(Box::new(NativeNet), vec!["ws".into()]);
    let h = hub.connect(&format!("ws://127.0.0.1:{port}/"));
    assert_ne!(h, 0);
    pump_until(&mut hub, |hub| hub.state(h) != NET_CONNECTING);
    assert_eq!(hub.state(h), NET_ERROR);
}
