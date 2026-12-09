//! E-11: WebSockets with binary frames (ABI imports `net_connect`, `net_state`, `net_send`,
//! `net_recv`, `net_close`; see `docs/abi.md`, "Network"). Nothing blocks: connect, then check
//! [`state`] each frame, [`send`] and drain [`recv`]. The game must list the scheme (`ws`,
//! `wss`) in `game.ron`'s `net`. On native (unit tests) the calls go to [`super::test_host`]
//! (`net_schemes`, `net_sockets`).

/// Largest frame [`send`] takes and [`recv`] returns (64 KiB).
pub const MAX_FRAME_BYTES: usize = 64 * 1024;

/// A connection's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetState {
    Connecting,
    Open,
    /// Closed by the server, or a handle that was closed or never handed out.
    Closed,
    /// The connection failed, broke, or exceeded a limit.
    Error,
}

/// Why [`send`] refused a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The handle is not open (never handed out, or closed with [`close`]) (-3).
    UnknownHandle,
    /// The frame is over [`MAX_FRAME_BYTES`] (-4).
    TooLarge,
    /// 256 frames are already waiting to be sent (-5).
    QueueFull,
    /// The connection is closed or failed (-6).
    NotOpen,
}

/// Starts connecting to `url`. `None` if the URL or its scheme is refused or 4 handles are in
/// use; a connection that fails later shows up as [`NetState::Error`].
pub fn connect(url: &str) -> Option<u32> {
    #[cfg(target_arch = "wasm32")]
    let handle =
        unsafe { super::host::ymer_net_connect(url.as_ptr() as usize as u32, url.len() as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    let handle = super::test_host::net_connect(url);
    (handle != 0).then_some(handle)
}

/// The connection's state.
pub fn state(handle: u32) -> NetState {
    #[cfg(target_arch = "wasm32")]
    let code = unsafe { super::host::ymer_net_state(handle) };
    #[cfg(not(target_arch = "wasm32"))]
    let code = super::test_host::net_state(handle);
    match code {
        0 => NetState::Connecting,
        1 => NetState::Open,
        3 => NetState::Error,
        _ => NetState::Closed,
    }
}

/// Queues one binary frame; it leaves at the end of this frame (or once the connection opens).
pub fn send(handle: u32, frame: &[u8]) -> Result<(), SendError> {
    #[cfg(target_arch = "wasm32")]
    let code = unsafe {
        super::host::ymer_net_send(handle, frame.as_ptr() as usize as u32, frame.len() as u32)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let code = super::test_host::net_send(handle, frame);
    match code {
        0.. => Ok(()),
        -4 => Err(SendError::TooLarge),
        -5 => Err(SendError::QueueFull),
        -6 => Err(SendError::NotOpen),
        _ => Err(SendError::UnknownHandle),
    }
}

/// The next received frame, or `None` if none is waiting (or the handle is unknown).
pub fn recv(handle: u32) -> Option<Vec<u8>> {
    super::assets::fetch(|out| {
        #[cfg(target_arch = "wasm32")]
        return unsafe {
            super::host::ymer_net_recv(handle, out.as_mut_ptr() as usize as u32, out.len() as u32)
        };
        #[cfg(not(target_arch = "wasm32"))]
        super::test_host::net_recv(handle, out)
    })
}

/// Closes the connection and frees the handle; frames not yet read are dropped.
pub fn close(handle: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        super::host::ymer_net_close(handle)
    };
    #[cfg(not(target_arch = "wasm32"))]
    super::test_host::net_close(handle);
}
