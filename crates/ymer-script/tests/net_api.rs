//! E-11 and E-12 host imports (`net_*`, `http_*`), exercised by hand-written WAT modules that
//! write what the host returned into their output row. The host is a fake that records calls.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{GameModule, HostApi, HttpCall};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

const DESC: &str = r#"{"components":[{"name":"Slots","fields":[
 {"name":"s","type":"u32x12"}],"default":{"s":[0,0,0,0,0,0,0,0,0,0,0,0]}}],
 "systems":[{"id":0,"name":"probe","reads":["Slots"],"writes":["Slots"]}]}"#;

const IMPORTS: &str = r#"
  (import "ymer" "net_connect" (func $connect (param i32 i32) (result i32)))
  (import "ymer" "net_state" (func $state (param i32) (result i32)))
  (import "ymer" "net_send" (func $send (param i32 i32 i32) (result i32)))
  (import "ymer" "net_recv" (func $recv (param i32 i32 i32) (result i32)))
  (import "ymer" "net_close" (func $close (param i32)))
  (import "ymer" "http_start" (func $hstart (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "ymer" "http_poll" (func $hpoll (param i32 i32 i32) (result i32)))
  (import "ymer" "http_cancel" (func $hcancel (param i32)))"#;

/// The system writes its results into its input row (12 u32 slots at `$a`). Memory is 3 pages
/// so a 64 KiB + 1 frame fits.
fn probe(body: &str) -> Vec<u8> {
    let json: String = DESC.replace('\n', "");
    format!(
        r#"(module
  {IMPORTS}
  (memory (export "memory") 3)
  (global $heap (mut i32) (i32.const 140000))
  (data (i32.const 1024) "{json_esc}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $heap))
    (global.set $heap (i32.add (global.get $heap) (local.get $n)))
    (local.get $p))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {jlen})))
  (func (export "ymer_run_system") (param $id i32) (param $dt f32) (param $ptr i32) (param $len i32) (result i64)
    (local $a i32)
    (local.set $a (i32.add (local.get $ptr) (i32.const 8)))
    {body}
    (i32.store (i32.add (local.get $ptr) (local.get $len)) (i32.const 0))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (i32.add (local.get $len) (i32.const 4))))))"#,
        json_esc = esc(json.as_bytes()),
        jlen = json.len(),
    )
    .into_bytes()
}

fn put_bytes(addr: u32, bytes: &[u8]) -> String {
    bytes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            format!(
                "(i32.store8 (i32.const {}) (i32.const {b}))",
                addr + i as u32
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn body(strings: &[(u32, &[u8])], calls: &[&str]) -> String {
    let mut out: Vec<String> = strings.iter().map(|(a, s)| put_bytes(*a, s)).collect();
    for (i, call) in calls.iter().enumerate() {
        out.push(format!(
            "(i32.store (i32.add (local.get $a) (i32.const {})) {call})",
            i * 4
        ));
    }
    out.join("\n")
}

fn run(m: &mut GameModule) -> anyhow::Result<Vec<i32>> {
    let mut b = RowsBuilder::new();
    b.push(0, &[0u8; 48]).unwrap();
    let out = m.run_system(0, 0.016, &b.finish())?;
    let parsed = parse_rows(&out.rows, 48).unwrap();
    Ok(parsed[0]
        .1
        .chunks(4)
        .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

/// Records every call; socket 7 is open and has "hello" then "!" waiting; request 3 is done
/// with status 201 and body "ok".
#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    inbox: Arc<Mutex<VecDeque<Vec<u8>>>>,
    response: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Fake {
    fn new() -> Fake {
        let f = Fake::default();
        f.inbox.lock().unwrap().extend([b"hello".to_vec()]);
        let mut blob = 201u32.to_le_bytes().to_vec();
        blob.extend_from_slice(b"ok");
        *f.response.lock().unwrap() = Some(blob);
        f
    }
    fn log(&self, s: String) {
        self.calls.lock().unwrap().push(s);
    }
}

impl HostApi for Fake {
    fn net_connect(&mut self, url: &str) -> u32 {
        self.log(format!("connect {url}"));
        7
    }
    fn net_state(&mut self, handle: u32) -> u32 {
        if handle == 7 { 1 } else { 2 }
    }
    fn net_send(&mut self, handle: u32, frame: &[u8]) -> i32 {
        self.log(format!(
            "send {handle} {}",
            String::from_utf8_lossy(frame)
        ));
        if handle == 7 { 0 } else { -3 }
    }
    fn net_peek(&mut self, handle: u32) -> Result<Option<usize>, i32> {
        if handle != 7 {
            return Err(-3);
        }
        Ok(self.inbox.lock().unwrap().front().map(Vec::len))
    }
    fn net_pop(&mut self, handle: u32) -> Option<Vec<u8>> {
        assert_eq!(handle, 7);
        self.inbox.lock().unwrap().pop_front()
    }
    fn net_close(&mut self, handle: u32) {
        self.log(format!("close {handle}"));
    }
    fn http_start(&mut self, call: HttpCall) -> u32 {
        self.log(format!(
            "http {} {} {:?} {}",
            call.method,
            call.url,
            call.headers,
            String::from_utf8_lossy(&call.body)
        ));
        3
    }
    fn http_peek(&mut self, id: u32) -> Result<Option<usize>, i32> {
        match (id, self.response.lock().unwrap().as_ref()) {
            (3, Some(b)) => Ok(Some(b.len())),
            (4, _) => Ok(None),
            (5, _) => Err(-7),
            _ => Err(-3),
        }
    }
    fn http_take(&mut self, id: u32) -> Option<Vec<u8>> {
        assert_eq!(id, 3);
        self.response.lock().unwrap().take()
    }
    fn http_cancel(&mut self, id: u32) {
        self.log(format!("cancel {id}"));
    }
}

const NET_STRINGS: &[(u32, &[u8])] = &[(2000, b"ws://h:1/x"), (2100, b"not a url"), (2200, b"hi")];

const NET_CALLS: &[&str] = &[
    "(call $connect (i32.const 2000) (i32.const 10))",
    "(call $connect (i32.const 2100) (i32.const 9))",
    "(call $state (i32.const 7))",
    "(call $send (i32.const 7) (i32.const 2200) (i32.const 2))",
    "(call $send (i32.const 7) (i32.const 0) (i32.const 65537))",
    "(call $recv (i32.const 7) (i32.const 3100) (i32.const 0))",
    "(call $recv (i32.const 7) (i32.const 3100) (i32.const 2))",
    "(call $recv (i32.const 7) (i32.const 3100) (i32.const 64))",
    "(i32.load8_u (i32.const 3100))",
    "(call $recv (i32.const 7) (i32.const 3100) (i32.const 64))",
    "(call $recv (i32.const 9) (i32.const 3100) (i32.const 64))",
    "(block (result i32) (call $close (i32.const 7)) (call $send (i32.const 7) (i32.const 0) (i32.const 65536)))",
];

#[test]
fn net_imports_check_limits_and_forward_to_the_host() {
    let mut m = GameModule::load(&probe(&body(NET_STRINGS, NET_CALLS))).unwrap();
    let host = Fake::new();
    let calls = Arc::clone(&host.calls);
    m.set_host(Box::new(host));
    let s = run(&mut m).unwrap();
    assert_eq!(s[0], 7, "connect");
    assert_eq!(s[1], 0, "a string without a scheme is not a url");
    assert_eq!(s[2], 1, "state");
    assert_eq!(s[3], 0, "send");
    assert_eq!(s[4], -4, "a frame over 64 KiB is refused before the copy");
    assert_eq!(s[5], 5, "size query");
    assert_eq!(s[6], -2, "too small: the frame stays");
    assert_eq!(s[7], 5, "recv");
    assert_eq!(s[8], i32::from(b'h'));
    assert_eq!(s[9], -1, "no frame waiting");
    assert_eq!(s[10], -3, "unknown handle");
    assert_eq!(s[11], 0, "exactly 64 KiB is allowed");
    let calls = calls.lock().unwrap();
    assert_eq!(calls[0], "connect ws://h:1/x");
    assert_eq!(calls[1], "send 7 hi");
    assert_eq!(calls[2], "close 7");
    assert_eq!(calls.len(), 4, "{calls:?}");
}

#[test]
fn net_imports_without_a_host_refuse() {
    let mut m = GameModule::load(&probe(&body(NET_STRINGS, NET_CALLS))).unwrap();
    let s = run(&mut m).unwrap();
    assert_eq!(s[0], 0, "connect");
    assert_eq!(s[2], 2, "state of an unknown handle is closed");
    assert_eq!(s[3], -3, "send");
    assert_eq!(s[5], -3, "recv");
}

#[test]
fn net_send_outside_memory_traps() {
    let b = "(drop (call $send (i32.const 7) (i32.const 0x7FFFFFF0) (i32.const 64)))";
    let mut m = GameModule::load(&probe(b)).unwrap();
    m.set_host(Box::new(Fake::new()));
    let err = run(&mut m).unwrap_err();
    assert!(format!("{err:#}").contains("net_send"), "{err:#}");
}

const HTTP_STRINGS: &[(u32, &[u8])] = &[
    (2000, b"POST"),
    (2010, b"https://api.example/x"),
    (2040, br#"{"X-A":"1","Accept":"text/plain"}"#),
    (2100, b"body"),
    (2110, b"get"),
    (2120, b"[1]"),
    (2130, br#"{"X":"a\r\nB: c"}"#),
    (2160, br#"{"X Y":"1"}"#),
    (2180, b"ftp:/x"),
];

fn http_calls() -> Vec<String> {
    let start = |m: (u32, u32), u: (u32, u32), h: (u32, u32), b: (u32, u32)| {
        format!(
            "(call $hstart (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {}))",
            m.0, m.1, u.0, u.1, h.0, h.1, b.0, b.1
        )
    };
    vec![
        start((2000, 4), (2010, 21), (2040, 33), (2100, 4)),
        start((2110, 3), (2010, 21), (0, 0), (0, 0)),
        start((2000, 4), (2010, 21), (2120, 3), (0, 0)),
        start((2000, 4), (2010, 21), (2130, 17), (0, 0)),
        start((2000, 4), (2010, 21), (2160, 11), (0, 0)),
        start((2000, 4), (2180, 6), (0, 0), (0, 0)),
        start((2000, 4), (2010, 21), (0, 0), (0, 65537)),
        "(call $hpoll (i32.const 3) (i32.const 3100) (i32.const 0))".into(),
        "(call $hpoll (i32.const 3) (i32.const 3100) (i32.const 4))".into(),
        "(i32.add (call $hpoll (i32.const 3) (i32.const 3100) (i32.const 64)) (i32.mul (i32.load (i32.const 3100)) (i32.const 1000)))".into(),
        "(i32.add (call $hpoll (i32.const 4) (i32.const 3100) (i32.const 64)) (i32.mul (call $hpoll (i32.const 5) (i32.const 3100) (i32.const 64)) (i32.const 10)))".into(),
        "(block (result i32) (call $hcancel (i32.const 4)) (call $hpoll (i32.const 3) (i32.const 3100) (i32.const 64)))".into(),
    ]
}

#[test]
fn http_imports_check_the_request_and_forward_to_the_host() {
    let calls_wat = http_calls();
    let calls_ref: Vec<&str> = calls_wat.iter().map(String::as_str).collect();
    let mut m = GameModule::load(&probe(&body(HTTP_STRINGS, &calls_ref))).unwrap();
    let host = Fake::new();
    let calls = Arc::clone(&host.calls);
    m.set_host(Box::new(host));
    let s = run(&mut m).unwrap();
    assert_eq!(s[0], 3, "http_start");
    assert_eq!(s[1], 0, "the method must be upper case");
    assert_eq!(s[2], 0, "headers must be a JSON object of strings");
    assert_eq!(s[3], 0, "a header value may not contain CR or LF");
    assert_eq!(s[4], 0, "a header name must be a token");
    assert_eq!(s[5], 0, "not a url");
    assert_eq!(s[6], 0, "a body over 64 KiB is refused before the copy");
    assert_eq!(s[7], 6, "size query: status (4 bytes) and body");
    assert_eq!(s[8], -2, "too small: the response stays");
    assert_eq!(s[9], 6 + 201 * 1000, "the blob starts with the status");
    assert_eq!(s[10], -1 + -7 * 10, "pending, failed");
    assert_eq!(s[11], -3, "a taken response is gone");
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls[0],
        r#"http POST https://api.example/x [("Accept", "text/plain"), ("X-A", "1")] body"#
    );
    assert_eq!(calls[1], "cancel 4");
    assert_eq!(calls.len(), 2, "{calls:?}");
}

#[test]
fn http_imports_without_a_host_refuse() {
    let calls_wat = http_calls();
    let calls_ref: Vec<&str> = calls_wat.iter().map(String::as_str).collect();
    let mut m = GameModule::load(&probe(&body(HTTP_STRINGS, &calls_ref))).unwrap();
    let s = run(&mut m).unwrap();
    assert_eq!(s[0], 0);
    assert_eq!(s[7], -3);
}

#[test]
fn url_scheme_rules() {
    use ymer_script::url_scheme;
    assert_eq!(url_scheme("ws://h:1/x"), Some("ws".to_string()));
    assert_eq!(url_scheme("WSS://h/x"), Some("wss".to_string()));
    assert_eq!(url_scheme("https://a.b/c?d=e"), Some("https".to_string()));
    assert_eq!(url_scheme("ws://"), None, "no host");
    assert_eq!(url_scheme("ws:/h"), None);
    assert_eq!(url_scheme("://h"), None);
    assert_eq!(url_scheme("ws://h x"), None, "whitespace");
    assert_eq!(url_scheme("w s://h"), None);
    assert_eq!(url_scheme(&format!("ws://{}", "a".repeat(2048))), None, "too long");
}
