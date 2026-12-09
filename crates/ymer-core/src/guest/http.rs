//! E-12: HTTP requests (ABI imports `http_start`, `http_poll`, `http_cancel`; see `docs/abi.md`,
//! "Network"). Start a request, then [`poll`] it once per frame until it is done. The game must
//! list the scheme (`http`, `https`) in `game.ron`'s `net`. On native (unit tests) the calls go
//! to [`super::test_host`] (`net_schemes`, `http_requests`, `http_results`).

/// A response. A status such as 404 or 500 is a response, not a failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Where a request stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Poll {
    Pending,
    /// The response; the id is freed.
    Done(Response),
    /// No connection, timeout, a body over 1 MiB, or an id that is unknown (never handed out,
    /// already done, cancelled or failed earlier).
    Failed,
}

/// Starts a request. `method` is upper case (`GET`, `POST`, ...); `headers` are name/value
/// pairs (names are HTTP tokens, values without control characters); `body` may be empty (at
/// most 64 KiB). `None` if anything is invalid, the scheme is refused or 4 requests are pending.
pub fn start(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Option<u32> {
    let mut json = String::new();
    if !headers.is_empty() {
        json.push('{');
        for (i, (name, value)) in headers.iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            super::json_str(&mut json, name);
            json.push(':');
            super::json_str(&mut json, value);
        }
        json.push('}');
    }
    #[cfg(target_arch = "wasm32")]
    let id = unsafe {
        super::host::ymer_http_start(
            method.as_ptr() as usize as u32,
            method.len() as u32,
            url.as_ptr() as usize as u32,
            url.len() as u32,
            json.as_ptr() as usize as u32,
            json.len() as u32,
            body.as_ptr() as usize as u32,
            body.len() as u32,
        )
    };
    #[cfg(not(target_arch = "wasm32"))]
    let id = super::test_host::http_start(method, url, &json, body);
    (id != 0).then_some(id)
}

fn raw_poll(id: u32, out: &mut [u8]) -> i32 {
    #[cfg(target_arch = "wasm32")]
    return unsafe {
        super::host::ymer_http_poll(id, out.as_mut_ptr() as usize as u32, out.len() as u32)
    };
    #[cfg(not(target_arch = "wasm32"))]
    super::test_host::http_poll(id, out)
}

/// Checks the request; [`Poll::Done`] once, then the id is gone.
pub fn poll(id: u32) -> Poll {
    let mut buf = vec![0u8; 1024];
    let mut n = raw_poll(id, &mut buf);
    if n == -2 {
        let size = raw_poll(id, &mut []);
        if size < 0 {
            return Poll::Failed;
        }
        buf = vec![0u8; size as usize];
        n = raw_poll(id, &mut buf);
    }
    match n {
        -1 => Poll::Pending,
        n if n >= 4 => {
            buf.truncate(n as usize);
            let status = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            Poll::Done(Response {
                status: u16::try_from(status).unwrap_or(u16::MAX),
                body: buf.split_off(4),
            })
        }
        _ => Poll::Failed,
    }
}

/// Forgets the request; its response is dropped.
pub fn cancel(id: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        super::host::ymer_http_cancel(id)
    };
    #[cfg(not(target_arch = "wasm32"))]
    super::test_host::http_cancel(id);
}
