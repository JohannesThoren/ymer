//! Guest helpers for the network imports (E-11 `guest::net`, E-12 `guest::http`), answered on
//! native by `guest::test_host`.

use ymer_core::guest::http::{self, Poll, Response};
use ymer_core::guest::net::{self, NetState, SendError};
use ymer_core::guest::test_host;

#[test]
fn net_round_trip_through_the_test_host() {
    test_host::reset();
    assert_eq!(net::connect("ws://relay.test/a"), None, "no schemes: no network");
    test_host::set(|h| h.net_schemes = vec!["ws".into()]);
    assert_eq!(net::connect("wss://relay.test/a"), None, "wss not allowed");
    assert_eq!(net::connect("not a url"), None);
    let h = net::connect("ws://relay.test/a").expect("a handle");
    assert_eq!(net::state(h), NetState::Open);
    assert_eq!(net::send(h, b"ping"), Ok(()));
    assert_eq!(
        net::send(h, &vec![0; net::MAX_FRAME_BYTES + 1]),
        Err(SendError::TooLarge)
    );
    assert_eq!(net::send(99, b"x"), Err(SendError::UnknownHandle));
    assert_eq!(net::recv(h), None);
    test_host::set(|h| {
        let s = h.net_sockets.get_mut(&1).unwrap();
        assert_eq!(s.url, "ws://relay.test/a");
        assert_eq!(s.sent, [b"ping".to_vec()]);
        s.inbox.push_back(b"pong".to_vec());
        s.inbox.push_back(vec![7; 5000]);
        s.inbox.push_back(Vec::new());
    });
    assert_eq!(net::recv(h).as_deref(), Some(&b"pong"[..]));
    assert_eq!(net::recv(h).map(|f| f.len()), Some(5000), "grows past 1 KiB");
    assert_eq!(net::recv(h), Some(Vec::new()), "an empty frame is a frame");
    assert_eq!(net::recv(h), None);
    test_host::set(|h| h.net_sockets.get_mut(&1).unwrap().state = 3);
    assert_eq!(net::state(h), NetState::Error);
    assert_eq!(net::send(h, b"x"), Err(SendError::NotOpen));
    net::close(h);
    assert_eq!(net::state(h), NetState::Closed, "a closed handle is unknown");
    assert_eq!(net::recv(h), None);
}

#[test]
fn at_most_four_handles() {
    test_host::reset();
    test_host::set(|h| h.net_schemes = vec!["ws".into()]);
    let hs: Vec<u32> = (0..4).filter_map(|_| net::connect("ws://a.test/")).collect();
    assert_eq!(hs, [1, 2, 3, 4]);
    assert_eq!(net::connect("ws://a.test/"), None);
    net::close(2);
    assert_eq!(net::connect("ws://a.test/"), Some(5), "handles are not reused");
}

#[test]
fn http_round_trip_through_the_test_host() {
    test_host::reset();
    assert_eq!(http::start("GET", "https://api.test/", &[], b""), None);
    test_host::set(|h| h.net_schemes = vec!["https".into()]);
    assert_eq!(http::start("get", "https://api.test/", &[], b""), None, "upper case");
    assert_eq!(http::start("GET", "ws://api.test/", &[], b""), None, "not http");
    let id = http::start(
        "POST",
        "https://api.test/score",
        &[("Content-Type", "application/json"), ("X-Q", "a\"b")],
        b"{}",
    )
    .expect("an id");
    assert_eq!(http::poll(id), Poll::Pending);
    test_host::set(|h| {
        let r = &h.http_requests[0];
        assert_eq!((r.id, r.method.as_str(), r.url.as_str()), (id, "POST", "https://api.test/score"));
        assert_eq!(
            r.headers_json,
            r#"{"Content-Type":"application/json","X-Q":"a\"b"}"#
        );
        assert_eq!(r.body, b"{}");
        h.http_results.insert(id, Some((201, vec![b'k'; 3000])));
    });
    assert_eq!(
        http::poll(id),
        Poll::Done(Response {
            status: 201,
            body: vec![b'k'; 3000]
        })
    );
    assert_eq!(http::poll(id), Poll::Failed, "a taken response is gone");

    let failed = http::start("GET", "https://api.test/x", &[], b"").unwrap();
    test_host::set(|h| {
        h.http_results.insert(failed, None);
    });
    assert_eq!(http::poll(failed), Poll::Failed);
    let cancelled = http::start("GET", "https://api.test/y", &[], b"").unwrap();
    http::cancel(cancelled);
    assert_eq!(http::poll(cancelled), Poll::Failed);
    test_host::set(|h| assert_eq!(h.http_cancelled, [cancelled]));
}
