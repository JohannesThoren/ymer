use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, ErrorEvent, MessageEvent, WebSocket};

use crate::WsEvent;

pub struct WsClient {
    socket: Option<WebSocket>,
    events: Rc<RefCell<VecDeque<WsEvent>>>,
    /// Meddelanden skickade före `Opened`; töms i `poll` när socketen öppnats.
    pending: RefCell<Vec<Vec<u8>>>,
    // Closures måste leva lika länge som socketen.
    _closures: Vec<Closure<dyn FnMut(JsValueAlias)>>,
}

type JsValueAlias = web_sys::Event;

impl WsClient {
    pub fn connect(url: &str) -> WsClient {
        let events: Rc<RefCell<VecDeque<WsEvent>>> = Rc::default();
        let socket = match WebSocket::new(url) {
            Ok(s) => s,
            Err(e) => {
                events
                    .borrow_mut()
                    .push_back(WsEvent::Error(format!("{e:?}")));
                return WsClient {
                    socket: None,
                    events,
                    pending: RefCell::default(),
                    _closures: Vec::new(),
                };
            }
        };
        socket.set_binary_type(BinaryType::Arraybuffer);
        let mut closures: Vec<Closure<dyn FnMut(JsValueAlias)>> = Vec::new();

        let q = events.clone();
        let on_open = Closure::<dyn FnMut(JsValueAlias)>::new(move |_| {
            q.borrow_mut().push_back(WsEvent::Opened);
        });
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        closures.push(on_open);

        let q = events.clone();
        let on_message = Closure::<dyn FnMut(JsValueAlias)>::new(move |e: web_sys::Event| {
            let Ok(msg) = e.dyn_into::<MessageEvent>() else {
                return;
            };
            // Textramar ignoreras.
            if let Ok(buf) = msg.data().dyn_into::<js_sys::ArrayBuffer>() {
                q.borrow_mut()
                    .push_back(WsEvent::Binary(js_sys::Uint8Array::new(&buf).to_vec()));
            }
        });
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        closures.push(on_message);

        let q = events.clone();
        let on_error = Closure::<dyn FnMut(JsValueAlias)>::new(move |e: web_sys::Event| {
            let text = e
                .dyn_into::<ErrorEvent>()
                .map(|e| e.message())
                .unwrap_or_else(|_| "WebSocket-fel".into());
            q.borrow_mut().push_back(WsEvent::Error(text));
        });
        socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        closures.push(on_error);

        let q = events.clone();
        let on_close = Closure::<dyn FnMut(JsValueAlias)>::new(move |e: web_sys::Event| {
            let _ = e.dyn_into::<CloseEvent>();
            q.borrow_mut().push_back(WsEvent::Closed);
        });
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        closures.push(on_close);

        WsClient {
            socket: Some(socket),
            events,
            pending: RefCell::default(),
            _closures: closures,
        }
    }

    /// Före `Opened` köas meddelandet, som på native.
    pub fn send(&self, bytes: Vec<u8>) {
        match &self.socket {
            Some(s) if s.ready_state() == WebSocket::OPEN => {
                let _ = s.send_with_u8_array(&bytes);
            }
            Some(_) => self.pending.borrow_mut().push(bytes),
            None => {}
        }
    }

    pub fn poll(&self) -> Vec<WsEvent> {
        if self.is_open() {
            for bytes in self.pending.borrow_mut().drain(..) {
                if let Some(s) = &self.socket {
                    let _ = s.send_with_u8_array(&bytes);
                }
            }
        }
        self.events.borrow_mut().drain(..).collect()
    }

    pub fn close(&self) {
        if let Some(s) = &self.socket {
            let _ = s.close();
        }
    }

    pub fn is_open(&self) -> bool {
        self.socket
            .as_ref()
            .is_some_and(|s| s.ready_state() == WebSocket::OPEN)
    }
}
