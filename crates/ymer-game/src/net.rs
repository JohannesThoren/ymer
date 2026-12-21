//! E-11 and E-12: the network a game module reaches through `net_*` and `http_*` (see
//! `docs/abi.md`, "Network").
//!
//! [`NetHub`] keeps the module's handles, queues and limits and checks the schemes `game.ron`
//! allows (`net: ["ws", "wss", "http", "https"]`). The connections themselves come from a
//! [`NetBackend`]: [`NativeNet`] over `ymer-net` (a thread per connection or request) or
//! [`LoopbackNet`], an in-memory network where a test plays the server, so multiplayer can be
//! tested headless. The hub is pumped by `GameRuntime` at the start and end of every frame;
//! nothing reaches the module between pumps.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use ymer_net::http::{HttpRequest, HttpResponse};
use ymer_script::{
    HttpCall, MAX_HTTP_REQUESTS, MAX_HTTP_RESPONSE_BYTES, MAX_NET_FRAME_BYTES, MAX_NET_HANDLES,
    MAX_NET_QUEUE_FRAMES, NET_CLOSED, NET_CONNECTING, NET_ERROR, NET_OPEN, NET_UNKNOWN, url_scheme,
};

/// What a connection reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetEvent {
    Opened,
    Frame(Vec<u8>),
    Closed,
    Error(String),
}

/// One WebSocket-like connection: binary frames, never blocking.
pub trait NetConnection: Send {
    /// Sends a frame. Only called while the connection is open.
    fn send(&mut self, frame: Vec<u8>);
    /// Everything that happened since the last call.
    fn poll(&mut self) -> Vec<NetEvent>;
    /// Closes the connection; later events are ignored.
    fn close(&mut self);
}

/// One HTTP request on its way.
pub trait HttpPending: Send {
    /// `Some` once: the response (any status) or why there is none.
    fn poll(&mut self) -> Option<Result<HttpResponse, String>>;
}

/// Where connections and requests come from.
pub trait NetBackend: Send {
    /// Starts connecting to `url` (scheme `ws` or `wss`). Failures arrive as events.
    fn connect(&mut self, url: &str) -> Box<dyn NetConnection>;
    /// Starts an HTTP request (scheme `http` or `https`).
    fn http(&mut self, request: HttpRequest) -> Box<dyn HttpPending>;
}

// ---------------------------------------------------------------- native

/// The real network over `ymer-net`: `WsClient` and `ymer_net::http` (a thread each).
/// `wss` and `https` need `ymer-net`'s `tls` feature. Only with the `native-net` feature.
#[cfg(feature = "native-net")]
pub struct NativeNet;

#[cfg(feature = "native-net")]
struct NativeConnection(ymer_net::WsClient);

#[cfg(feature = "native-net")]
impl NetConnection for NativeConnection {
    fn send(&mut self, frame: Vec<u8>) {
        self.0.send(frame);
    }
    fn poll(&mut self) -> Vec<NetEvent> {
        self.0
            .poll()
            .into_iter()
            .map(|e| match e {
                ymer_net::WsEvent::Opened => NetEvent::Opened,
                ymer_net::WsEvent::Binary(b) => NetEvent::Frame(b),
                ymer_net::WsEvent::Closed => NetEvent::Closed,
                ymer_net::WsEvent::Error(why) => NetEvent::Error(why),
            })
            .collect()
    }
    fn close(&mut self) {
        self.0.close();
    }
}

#[cfg(feature = "native-net")]
struct NativeRequest(ymer_net::http::Pending);

#[cfg(feature = "native-net")]
impl HttpPending for NativeRequest {
    fn poll(&mut self) -> Option<Result<HttpResponse, String>> {
        self.0.poll().map(|r| r.map_err(|e| e.0))
    }
}

#[cfg(feature = "native-net")]
impl NetBackend for NativeNet {
    fn connect(&mut self, url: &str) -> Box<dyn NetConnection> {
        Box::new(NativeConnection(ymer_net::WsClient::connect(url)))
    }
    fn http(&mut self, request: HttpRequest) -> Box<dyn HttpPending> {
        Box::new(NativeRequest(ymer_net::http::send(request)))
    }
}

// ------------------------------------------------------------ unsupported

/// The network on a platform without one in the engine (3DS for now; the `native-net` feature is
/// off). The ABI is unchanged: `net_connect` gives a handle whose state becomes `NET_ERROR`, and
/// `http_poll` reports a failed request (-7), each with the reason "stöds inte" in the log.
pub struct UnsupportedNet;

const UNSUPPORTED: &str = "nätverk stöds inte på den här plattformen";

struct UnsupportedConnection(bool);

impl NetConnection for UnsupportedConnection {
    fn send(&mut self, _frame: Vec<u8>) {}
    fn poll(&mut self) -> Vec<NetEvent> {
        if std::mem::replace(&mut self.0, true) {
            Vec::new()
        } else {
            vec![NetEvent::Error(UNSUPPORTED.into())]
        }
    }
    fn close(&mut self) {}
}

struct UnsupportedRequest(bool);

impl HttpPending for UnsupportedRequest {
    fn poll(&mut self) -> Option<Result<HttpResponse, String>> {
        (!std::mem::replace(&mut self.0, true)).then(|| Err(UNSUPPORTED.into()))
    }
}

impl NetBackend for UnsupportedNet {
    fn connect(&mut self, _url: &str) -> Box<dyn NetConnection> {
        Box::new(UnsupportedConnection(false))
    }
    fn http(&mut self, _request: HttpRequest) -> Box<dyn HttpPending> {
        Box::new(UnsupportedRequest(false))
    }
}

/// The platform's network: [`NativeNet`] with `native-net`, otherwise [`UnsupportedNet`].
pub fn default_backend() -> Box<dyn NetBackend> {
    #[cfg(feature = "native-net")]
    return Box::new(NativeNet);
    #[cfg(not(feature = "native-net"))]
    return Box::new(UnsupportedNet);
}

// ---------------------------------------------------------------- loopback

type HttpHandler = dyn Fn(&HttpRequest) -> Result<HttpResponse, String> + Send + Sync;

#[derive(Default)]
struct LoopbackInner {
    listening: BTreeSet<String>,
    /// Server sides of connections not yet taken with [`LoopbackNet::accept`], per URL.
    waiting: BTreeMap<String, VecDeque<LoopbackPeer>>,
    http: Option<Arc<HttpHandler>>,
}

/// An in-memory network for tests. A URL accepts connections after [`LoopbackNet::listen`]
/// (others fail as refused); the test takes the server side with [`LoopbackNet::accept`] and
/// talks through the [`LoopbackPeer`]. HTTP requests go to the handler set with
/// [`LoopbackNet::serve_http`] (without one they fail). Clones share the network, so several
/// `GameRuntime`s (players) can use one, with the test as the relay.
#[derive(Clone, Default)]
pub struct LoopbackNet {
    inner: Arc<Mutex<LoopbackInner>>,
}

#[derive(Default)]
struct Pipe {
    to_client: VecDeque<NetEvent>,
    to_server: VecDeque<Vec<u8>>,
    client_closed: bool,
    server_closed: bool,
}

/// The server side of one loopback connection.
#[derive(Clone)]
pub struct LoopbackPeer {
    pipe: Arc<Mutex<Pipe>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LoopbackNet {
    pub fn new() -> LoopbackNet {
        LoopbackNet::default()
    }

    /// Connections to `url` succeed from now on.
    pub fn listen(&self, url: &str) {
        lock(&self.inner).listening.insert(url.to_string());
    }

    /// The server side of the oldest connection to `url` not yet taken.
    pub fn accept(&self, url: &str) -> Option<LoopbackPeer> {
        lock(&self.inner).waiting.get_mut(url)?.pop_front()
    }

    /// Answers every HTTP request with `handler` (on the next pump).
    pub fn serve_http(
        &self,
        handler: impl Fn(&HttpRequest) -> Result<HttpResponse, String> + Send + Sync + 'static,
    ) {
        lock(&self.inner).http = Some(Arc::new(handler));
    }
}

impl LoopbackPeer {
    /// Sends a frame to the module (ignored once either side has closed).
    pub fn send(&self, frame: &[u8]) {
        let mut p = lock(&self.pipe);
        if !p.client_closed && !p.server_closed {
            p.to_client.push_back(NetEvent::Frame(frame.to_vec()));
        }
    }

    /// The next frame the module sent.
    pub fn recv(&self) -> Option<Vec<u8>> {
        lock(&self.pipe).to_server.pop_front()
    }

    /// Closes the connection from the server side; the module sees state closed.
    pub fn close(&self) {
        let mut p = lock(&self.pipe);
        if !p.server_closed {
            p.server_closed = true;
            p.to_client.push_back(NetEvent::Closed);
        }
    }

    /// Breaks the connection; the module sees state error.
    pub fn fail(&self, why: &str) {
        let mut p = lock(&self.pipe);
        p.server_closed = true;
        p.to_client.push_back(NetEvent::Error(why.to_string()));
    }

    /// Has the module's side closed the connection (`net_close`, or the hub after an error)?
    pub fn is_closed(&self) -> bool {
        lock(&self.pipe).client_closed
    }
}

struct LoopbackConnection {
    pipe: Arc<Mutex<Pipe>>,
}

impl NetConnection for LoopbackConnection {
    fn send(&mut self, frame: Vec<u8>) {
        let mut p = lock(&self.pipe);
        if !p.client_closed && !p.server_closed {
            p.to_server.push_back(frame);
        }
    }
    fn poll(&mut self) -> Vec<NetEvent> {
        lock(&self.pipe).to_client.drain(..).collect()
    }
    fn close(&mut self) {
        lock(&self.pipe).client_closed = true;
    }
}

struct LoopbackRequest(Option<Result<HttpResponse, String>>);

impl HttpPending for LoopbackRequest {
    fn poll(&mut self) -> Option<Result<HttpResponse, String>> {
        self.0.take()
    }
}

impl NetBackend for LoopbackNet {
    fn connect(&mut self, url: &str) -> Box<dyn NetConnection> {
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let mut inner = lock(&self.inner);
        let first = if inner.listening.contains(url) {
            inner
                .waiting
                .entry(url.to_string())
                .or_default()
                .push_back(LoopbackPeer {
                    pipe: Arc::clone(&pipe),
                });
            NetEvent::Opened
        } else {
            NetEvent::Error(format!("{url}: connection refused (loopback)"))
        };
        lock(&pipe).to_client.push_back(first);
        Box::new(LoopbackConnection { pipe })
    }

    fn http(&mut self, request: HttpRequest) -> Box<dyn HttpPending> {
        let handler = lock(&self.inner).http.clone();
        let result = match handler {
            Some(h) => h(&request),
            None => Err(format!("{}: no HTTP handler (loopback)", request.url)),
        };
        Box::new(LoopbackRequest(Some(result)))
    }
}

// ---------------------------------------------------------------- the hub

struct Socket {
    url: String,
    conn: Box<dyn NetConnection>,
    state: u32,
    inbox: VecDeque<Vec<u8>>,
    outbox: VecDeque<Vec<u8>>,
}

impl Socket {
    fn fail(&mut self, why: &str) {
        log::warn!("net {}: {why}", self.url);
        self.state = NET_ERROR;
        self.outbox.clear();
        self.conn.close();
    }
}

enum Request {
    Pending(String, Box<dyn HttpPending>),
    /// `u32` status, then the body.
    Done(Vec<u8>),
    Failed,
}

/// Codes from `docs/abi.md`, "Network".
const QUEUE_FULL: i32 = -5;
const NOT_OPEN: i32 = -6;
const FAILED: i32 = -7;
const TOO_LARGE: i32 = -4;

/// One module's network: at most [`MAX_NET_HANDLES`] connections and [`MAX_HTTP_REQUESTS`]
/// requests, frames of at most 64 KiB, queues of at most 256 frames each way. The methods
/// are the host side of the imports; refusals are logged (`log::warn`).
pub struct NetHub {
    backend: Box<dyn NetBackend>,
    schemes: Vec<String>,
    sockets: BTreeMap<u32, Socket>,
    next_socket: u32,
    requests: BTreeMap<u32, Request>,
    next_request: u32,
}

impl NetHub {
    /// A hub over `backend` that allows the schemes in `schemes` (`game.ron`'s `net`).
    pub fn new(backend: Box<dyn NetBackend>, schemes: Vec<String>) -> NetHub {
        NetHub {
            backend,
            schemes,
            sockets: BTreeMap::new(),
            next_socket: 1,
            requests: BTreeMap::new(),
            next_request: 1,
        }
    }

    /// Replaces the backend for new connections and requests; open ones keep theirs.
    pub fn set_backend(&mut self, backend: Box<dyn NetBackend>) {
        self.backend = backend;
    }

    fn allowed(&self, url: &str, kinds: [&str; 2]) -> bool {
        let Some(scheme) = url_scheme(url) else {
            log::warn!("net: {url:?} is not a URL");
            return false;
        };
        if !kinds.contains(&scheme.as_str()) {
            log::warn!(
                "net: {url:?}: the scheme must be {} or {}",
                kinds[0],
                kinds[1]
            );
            return false;
        }
        if !self.schemes.iter().any(|s| s.eq_ignore_ascii_case(&scheme)) {
            log::warn!("net: {url:?}: the scheme {scheme:?} is not in game.ron's net list");
            return false;
        }
        true
    }

    /// `net_connect`: a new handle (never reused), or 0.
    pub fn connect(&mut self, url: &str) -> u32 {
        if !self.allowed(url, ["ws", "wss"]) {
            return 0;
        }
        if self.sockets.len() >= MAX_NET_HANDLES {
            log::warn!("net: {url:?}: all {MAX_NET_HANDLES} handles are in use");
            return 0;
        }
        let handle = self.next_socket;
        self.next_socket = self.next_socket.saturating_add(1);
        let conn = self.backend.connect(url);
        self.sockets.insert(
            handle,
            Socket {
                url: url.to_string(),
                conn,
                state: NET_CONNECTING,
                inbox: VecDeque::new(),
                outbox: VecDeque::new(),
            },
        );
        handle
    }

    /// `net_state`; an unknown handle is closed.
    pub fn state(&self, handle: u32) -> u32 {
        self.sockets.get(&handle).map_or(NET_CLOSED, |s| s.state)
    }

    /// `net_send`: 0 queued (also while connecting), -3 unknown, -4 too large, -5 queue full,
    /// -6 closed or failed.
    pub fn send(&mut self, handle: u32, frame: &[u8]) -> i32 {
        let Some(socket) = self.sockets.get_mut(&handle) else {
            return NET_UNKNOWN;
        };
        if frame.len() > MAX_NET_FRAME_BYTES {
            return TOO_LARGE;
        }
        if socket.state == NET_CLOSED || socket.state == NET_ERROR {
            return NOT_OPEN;
        }
        if socket.outbox.len() >= MAX_NET_QUEUE_FRAMES {
            return QUEUE_FULL;
        }
        socket.outbox.push_back(frame.to_vec());
        0
    }

    /// The size of the next received frame (`net_recv`); `Err(-3)` for an unknown handle.
    pub fn peek(&self, handle: u32) -> Result<Option<usize>, i32> {
        let socket = self.sockets.get(&handle).ok_or(NET_UNKNOWN)?;
        Ok(socket.inbox.front().map(Vec::len))
    }

    /// Takes the next received frame.
    pub fn pop(&mut self, handle: u32) -> Option<Vec<u8>> {
        self.sockets.get_mut(&handle)?.inbox.pop_front()
    }

    /// `net_close`: closes the connection and frees the handle.
    pub fn close(&mut self, handle: u32) {
        if let Some(mut socket) = self.sockets.remove(&handle) {
            socket.conn.close();
        }
    }

    /// `http_start`: a new id (never reused), or 0.
    pub fn http_start(&mut self, call: HttpCall) -> u32 {
        if !self.allowed(&call.url, ["http", "https"]) {
            return 0;
        }
        if self.requests.len() >= MAX_HTTP_REQUESTS {
            log::warn!(
                "http: {:?}: {MAX_HTTP_REQUESTS} requests are already pending",
                call.url
            );
            return 0;
        }
        let id = self.next_request;
        self.next_request = self.next_request.saturating_add(1);
        let url = call.url.clone();
        let pending = self.backend.http(HttpRequest {
            method: call.method,
            url: call.url,
            headers: call.headers,
            body: call.body,
        });
        self.requests.insert(id, Request::Pending(url, pending));
        id
    }

    /// The size of the response blob (`http_poll`): `Ok(None)` pending, `Err(-3)` unknown,
    /// `Err(-7)` failed (the id is freed).
    pub fn http_peek(&mut self, id: u32) -> Result<Option<usize>, i32> {
        match self.requests.get(&id) {
            None => Err(NET_UNKNOWN),
            Some(Request::Pending(..)) => Ok(None),
            Some(Request::Done(blob)) => Ok(Some(blob.len())),
            Some(Request::Failed) => {
                self.requests.remove(&id);
                Err(FAILED)
            }
        }
    }

    /// Takes a finished response blob and frees the id.
    pub fn http_take(&mut self, id: u32) -> Option<Vec<u8>> {
        match self.requests.remove(&id)? {
            Request::Done(blob) => Some(blob),
            other => {
                self.requests.insert(id, other);
                None
            }
        }
    }

    /// `http_cancel`: forgets the request; its response is dropped.
    pub fn http_cancel(&mut self, id: u32) {
        self.requests.remove(&id);
    }

    /// Moves what arrived into the queues and sends what the module queued (once the
    /// connection is open). Called by `GameRuntime` at the start and end of each frame.
    pub fn pump(&mut self) {
        for socket in self.sockets.values_mut() {
            for event in socket.conn.poll() {
                match event {
                    NetEvent::Opened if socket.state == NET_CONNECTING => socket.state = NET_OPEN,
                    NetEvent::Opened => {}
                    NetEvent::Frame(_) if socket.state == NET_ERROR => {}
                    NetEvent::Frame(frame) if frame.len() > MAX_NET_FRAME_BYTES => socket.fail(
                        &format!("a frame of {} bytes is over the 64 KiB limit", frame.len()),
                    ),
                    NetEvent::Frame(_) if socket.inbox.len() >= MAX_NET_QUEUE_FRAMES => {
                        socket.fail("the module did not read: the receive queue (256) is full");
                    }
                    NetEvent::Frame(frame) => socket.inbox.push_back(frame),
                    NetEvent::Closed => {
                        if socket.state != NET_ERROR {
                            socket.state = NET_CLOSED;
                        }
                    }
                    NetEvent::Error(why) => {
                        if socket.state != NET_ERROR {
                            socket.fail(&why);
                        }
                    }
                }
            }
            match socket.state {
                NET_OPEN => {
                    for frame in socket.outbox.drain(..) {
                        socket.conn.send(frame);
                    }
                }
                NET_CLOSED | NET_ERROR => socket.outbox.clear(),
                _ => {}
            }
        }
        for request in self.requests.values_mut() {
            let Request::Pending(url, pending) = request else {
                continue;
            };
            let Some(result) = pending.poll() else {
                continue;
            };
            *request = match result {
                Ok(response) if response.body.len() > MAX_HTTP_RESPONSE_BYTES => {
                    log::warn!(
                        "http {url}: the response ({} bytes) is over the 1 MiB limit",
                        response.body.len()
                    );
                    Request::Failed
                }
                Ok(response) => {
                    let mut blob = u32::from(response.status).to_le_bytes().to_vec();
                    blob.extend_from_slice(&response.body);
                    Request::Done(blob)
                }
                Err(why) => {
                    log::warn!("http {url}: {why}");
                    Request::Failed
                }
            };
        }
    }
}
