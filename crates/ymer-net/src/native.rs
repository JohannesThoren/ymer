use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message};

use crate::WsEvent;

enum Cmd {
    Send(Vec<u8>),
    Close,
}

pub struct WsClient {
    cmds: Sender<Cmd>,
    // Mutex gör klienten `Sync` så att den kan ligga i en ECS-resurs.
    events: Mutex<Receiver<WsEvent>>,
    open: Arc<AtomicBool>,
}

fn would_block(e: &Error) -> bool {
    matches!(e, Error::Io(io) if io.kind() == ErrorKind::WouldBlock)
}

impl WsClient {
    /// Startar anslutningen i bakgrunden. `send` före `Opened` köas.
    pub fn connect(url: &str) -> WsClient {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        let open = Arc::new(AtomicBool::new(false));
        let flag = open.clone();
        let url = url.to_string();
        thread::spawn(move || run(&url, cmd_rx, ev_tx, flag));
        WsClient {
            cmds: cmd_tx,
            events: Mutex::new(ev_rx),
            open,
        }
    }

    pub fn send(&self, bytes: Vec<u8>) {
        let _ = self.cmds.send(Cmd::Send(bytes));
    }

    /// Tömmer köade händelser.
    pub fn poll(&self) -> Vec<WsEvent> {
        match self.events.lock() {
            Ok(rx) => rx.try_iter().collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn close(&self) {
        let _ = self.cmds.send(Cmd::Close);
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }
}

fn run(url: &str, cmds: Receiver<Cmd>, events: Sender<WsEvent>, open: Arc<AtomicBool>) {
    let mut ws = match tungstenite::connect(url) {
        Ok((ws, _)) => ws,
        Err(e) => {
            let _ = events.send(WsEvent::Error(e.to_string()));
            return;
        }
    };
    // Läsningen får inte blockera, annars fastnar skickandet bakom den.
    let tcp: Option<&TcpStream> = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        #[cfg(feature = "tls")]
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    };
    if let Some(s) = tcp {
        let _ = s.set_nonblocking(true);
    }
    open.store(true, Ordering::SeqCst);
    let _ = events.send(WsEvent::Opened);

    let finish = |events: &Sender<WsEvent>, open: &AtomicBool| {
        open.store(false, Ordering::SeqCst);
        let _ = events.send(WsEvent::Closed);
    };

    loop {
        loop {
            match cmds.try_recv() {
                Ok(Cmd::Send(b)) => match ws.send(Message::binary(b)) {
                    Ok(()) => {}
                    Err(e) if would_block(&e) => {}
                    Err(e) => {
                        let _ = events.send(WsEvent::Error(e.to_string()));
                        finish(&events, &open);
                        return;
                    }
                },
                Ok(Cmd::Close) => {
                    let _ = ws.close(None);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // Klienten är släppt: stäng artigt och sluta.
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    open.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }
        match ws.read() {
            Ok(Message::Binary(b)) => {
                let _ = events.send(WsEvent::Binary(b.to_vec()));
                continue; // fler kan vänta
            }
            Ok(Message::Close(_)) | Err(Error::ConnectionClosed) | Err(Error::AlreadyClosed) => {
                finish(&events, &open);
                return;
            }
            Ok(_) => {}
            Err(e) if would_block(&e) => {}
            Err(e) => {
                let _ = events.send(WsEvent::Error(e.to_string()));
                finish(&events, &open);
                return;
            }
        }
        match ws.flush() {
            Err(e)
                if !would_block(&e)
                    && !matches!(e, Error::ConnectionClosed | Error::AlreadyClosed) =>
            {
                let _ = events.send(WsEvent::Error(e.to_string()));
                finish(&events, &open);
                return;
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(2));
    }
}
