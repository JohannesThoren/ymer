use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use tungstenite::Message;
use ymer_net::{WsClient, WsEvent};

/// Samlar händelser tills `pred` ger Some eller tiden går ut.
fn wait_for<T>(client: &WsClient, mut pred: impl FnMut(&WsEvent) -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        for ev in client.poll() {
            if let Some(v) = pred(&ev) {
                return Some(v);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

fn server(
    on_conn: impl FnOnce(tungstenite::WebSocket<std::net::TcpStream>) + Send + 'static,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        on_conn(tungstenite::accept(stream).unwrap());
    });
    url
}

#[test]
fn connects_and_echoes_binary() {
    let url = server(|mut ws| {
        while let Ok(msg) = ws.read() {
            if msg.is_binary() {
                ws.send(msg).unwrap();
            }
        }
    });
    let client = WsClient::connect(&url);
    assert!(wait_for(&client, |e| matches!(e, WsEvent::Opened).then_some(())).is_some());
    assert!(client.is_open());
    client.send(vec![1, 2, 3]);
    let got = wait_for(&client, |e| match e {
        WsEvent::Binary(b) => Some(b.clone()),
        _ => None,
    });
    assert_eq!(got, Some(vec![1, 2, 3]));
}

#[test]
fn send_before_open_is_queued() {
    let url = server(|mut ws| {
        if let Ok(msg) = ws.read() {
            ws.send(msg).unwrap();
        }
    });
    let client = WsClient::connect(&url);
    client.send(vec![9, 9]); // innan Opened
    let got = wait_for(&client, |e| match e {
        WsEvent::Binary(b) => Some(b.clone()),
        _ => None,
    });
    assert_eq!(got, Some(vec![9, 9]));
}

#[test]
fn reports_close_when_server_closes() {
    let url = server(|mut ws| {
        let _ = ws.close(None);
        let _ = ws.flush();
        while ws.read().is_ok() {}
    });
    let client = WsClient::connect(&url);
    assert!(wait_for(&client, |e| matches!(e, WsEvent::Closed).then_some(())).is_some());
    assert!(!client.is_open());
}

#[test]
fn connect_to_dead_port_reports_error() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let client = WsClient::connect(&format!("ws://127.0.0.1:{port}"));
    let err = wait_for(&client, |e| match e {
        WsEvent::Error(s) => Some(s.clone()),
        _ => None,
    });
    assert!(err.is_some(), "borde ge Error");
    assert!(!client.is_open());
}

#[test]
fn text_frames_from_server_are_ignored_not_fatal() {
    let url = server(|mut ws| {
        ws.send(Message::text("hej")).unwrap();
        ws.send(Message::binary(vec![7])).unwrap();
        while ws.read().is_ok() {}
    });
    let client = WsClient::connect(&url);
    let got = wait_for(&client, |e| match e {
        WsEvent::Binary(b) => Some(b.clone()),
        _ => None,
    });
    assert_eq!(got, Some(vec![7]));
}
