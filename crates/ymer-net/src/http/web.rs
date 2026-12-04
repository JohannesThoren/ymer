use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestInit, Response};

use super::{HttpError, HttpRequest, HttpResponse};

type Slot = Rc<RefCell<Option<Result<HttpResponse, HttpError>>>>;

/// Ett förfrågan på väg (webbläsarens `fetch`). Webben har en tråd, så `Rc` räcker.
pub struct Pending {
    slot: Slot,
}

impl Pending {
    /// `Some` en enda gång: när svaret (eller felet) kommit. Därefter `None`.
    pub fn poll(&mut self) -> Option<Result<HttpResponse, HttpError>> {
        self.slot.borrow_mut().take()
    }
}

pub fn send(req: HttpRequest) -> Pending {
    let slot: Slot = Rc::default();
    let out = slot.clone();
    wasm_bindgen_futures::spawn_local(async move {
        *out.borrow_mut() = Some(fetch(req).await);
    });
    Pending { slot }
}

fn js_err(e: wasm_bindgen::JsValue) -> HttpError {
    HttpError(
        e.as_string()
            .or_else(|| js_sys::JSON::stringify(&e).ok().and_then(|s| s.as_string()))
            .unwrap_or_else(|| "okänt fel".into()),
    )
}

async fn fetch(req: HttpRequest) -> Result<HttpResponse, HttpError> {
    let window = web_sys::window().ok_or_else(|| HttpError("inget fönster".into()))?;
    let headers = Headers::new().map_err(js_err)?;
    for (name, value) in &req.headers {
        headers.set(name, value).map_err(js_err)?;
    }
    let init = RequestInit::new();
    // Samma tidsgräns som native (10 s): en server som aldrig svarar får inte hänga fast menyn.
    init.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(10_000)));
    init.set_method(&req.method);
    init.set_headers(&headers);
    if !req.body.is_empty() {
        init.set_body(&js_sys::Uint8Array::from(req.body.as_slice()));
    }
    let response = JsFuture::from(window.fetch_with_str_and_init(&req.url, &init))
        .await
        .map_err(js_err)?
        .dyn_into::<Response>()
        .map_err(|_| HttpError("fetch gav inget svar".into()))?;
    let status = response.status();
    let buffer = JsFuture::from(response.array_buffer().map_err(js_err)?)
        .await
        .map_err(js_err)?;
    Ok(HttpResponse {
        status,
        body: js_sys::Uint8Array::new(&buffer).to_vec(),
    })
}
