//! Webbens modlager: sparar `.pak`-filer i IndexedDB och hämtar dem med en filväljare.
//!
//! Allt asynkront i webbläsaren rapporterar tillbaka genom en [`WebInbox`] som appen tömmer
//! varje frame, så spelloopen aldrig väntar. Filväljaren och IndexedDB finns inte i Node och
//! prövas därför bara i en riktig webbläsare.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Event, HtmlInputElement, IdbDatabase, IdbFactory, IdbObjectStore, IdbOpenDbRequest, IdbRequest,
    IdbTransaction, IdbTransactionMode,
};

use crate::mod_store::{MAX_PAK_BYTES, MemoryStore, ModStore, WebModEvent};

const DB_NAME: &str = "ymer-mods";
const STORE_NAME: &str = "paks";

/// Händelser från webbläsaren på väg till appen. Klonar delar samma kö.
#[derive(Clone, Default)]
pub struct WebInbox(Rc<RefCell<Vec<WebModEvent>>>);

impl WebInbox {
    pub fn push(&self, event: WebModEvent) {
        self.0.borrow_mut().push(event);
    }

    /// Alla väntande händelser i den ordning de kom; kön töms.
    pub fn drain(&self) -> Vec<WebModEvent> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

fn js_message(value: &JsValue) -> String {
    if let Some(error) = value.dyn_ref::<web_sys::DomException>() {
        return format!("{}: {}", error.name(), error.message());
    }
    value
        .as_string()
        .or_else(|| {
            js_sys::JSON::stringify(value)
                .ok()
                .and_then(|s| s.as_string())
        })
        .unwrap_or_else(|| "okänt fel".to_string())
}

/// Gör en `IdbRequest` till en framtid som ger resultatet.
async fn request_result(request: &IdbRequest) -> Result<JsValue, String> {
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let req = request.clone();
        let on_ok = Closure::once_into_js(move |_: Event| {
            let _ = resolve.call1(&JsValue::NULL, &req.result().unwrap_or(JsValue::UNDEFINED));
        });
        let req = request.clone();
        let on_err = Closure::once_into_js(move |_: Event| {
            let error = req
                .error()
                .ok()
                .flatten()
                .map(JsValue::from)
                .unwrap_or(JsValue::UNDEFINED);
            let _ = reject.call1(&JsValue::NULL, &error);
        });
        request.set_onsuccess(Some(on_ok.unchecked_ref()));
        request.set_onerror(Some(on_err.unchecked_ref()));
    });
    let result = JsFuture::from(promise).await.map_err(|e| js_message(&e));
    request.set_onsuccess(None);
    request.set_onerror(None);
    result
}

fn request_of(event: &Event) -> Option<IdbRequest> {
    event.target()?.dyn_into::<IdbRequest>().ok()
}

/// Väntar tills transaktionen är färdigskriven (inte bara tills förfrågan lyckats).
async fn transaction_done(tx: &IdbTransaction) -> Result<(), String> {
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let on_ok = Closure::once_into_js(move |_: Event| {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let tx_err = tx.clone();
        let on_err = Closure::once_into_js(move |_: Event| {
            let error = tx_err
                .error()
                .map(JsValue::from)
                .unwrap_or(JsValue::UNDEFINED);
            let _ = reject.call1(&JsValue::NULL, &error);
        });
        tx.set_oncomplete(Some(on_ok.unchecked_ref()));
        tx.set_onerror(Some(on_err.unchecked_ref()));
        tx.set_onabort(Some(on_err.unchecked_ref()));
    });
    JsFuture::from(promise)
        .await
        .map(|_| ())
        .map_err(|e| js_message(&e))
}

fn factory() -> Result<IdbFactory, String> {
    web_sys::window()
        .ok_or_else(|| "inget fönster".to_string())?
        .indexed_db()
        .map_err(|e| js_message(&e))?
        .ok_or_else(|| "IndexedDB saknas".to_string())
}

async fn open_db() -> Result<IdbDatabase, String> {
    let open: IdbOpenDbRequest = factory()?
        .open_with_u32(DB_NAME, 1)
        .map_err(|e| js_message(&e))?;
    let on_upgrade = Closure::once_into_js(move |e: Event| {
        if let Some(request) = request_of(&e)
            && let Ok(result) = request.result()
            && let Ok(db) = result.dyn_into::<IdbDatabase>()
        {
            let _ = db.create_object_store(STORE_NAME);
        }
    });
    open.set_onupgradeneeded(Some(on_upgrade.unchecked_ref()));
    let db = request_result(open.unchecked_ref::<IdbRequest>()).await;
    open.set_onupgradeneeded(None);
    let db = db?;
    db.dyn_into::<IdbDatabase>()
        .map_err(|_| "oväntat svar från IndexedDB".to_string())
}

fn object_store(
    db: &IdbDatabase,
    mode: IdbTransactionMode,
) -> Result<(IdbTransaction, IdbObjectStore), String> {
    let tx = db
        .transaction_with_str_and_mode(STORE_NAME, mode)
        .map_err(|e| js_message(&e))?;
    let store = tx.object_store(STORE_NAME).map_err(|e| js_message(&e))?;
    Ok((tx, store))
}

async fn read_all(db: &IdbDatabase) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (_, store) = object_store(db, IdbTransactionMode::Readonly)?;
    let keys_request = store.get_all_keys().map_err(|e| js_message(&e))?;
    let values_request = store.get_all().map_err(|e| js_message(&e))?;
    let keys = Array::from(&request_result(&keys_request).await?);
    let values = Array::from(&request_result(&values_request).await?);
    let mut out = Vec::new();
    for (key, value) in keys.iter().zip(values.iter()) {
        if let Some(name) = key.as_string() {
            out.push((name, Uint8Array::new(&value).to_vec()));
        }
    }
    Ok(out)
}

async fn write_one(name: String, bytes: Vec<u8>) -> Result<(), String> {
    let db = open_db().await?;
    let (tx, store) = object_store(&db, IdbTransactionMode::Readwrite)?;
    store
        .put_with_key(
            &Uint8Array::from(bytes.as_slice()),
            &JsValue::from_str(&name),
        )
        .map_err(|e| js_message(&e))?;
    let result = transaction_done(&tx).await;
    db.close();
    result
}

async fn delete_one(name: String) -> Result<(), String> {
    let db = open_db().await?;
    let (tx, store) = object_store(&db, IdbTransactionMode::Readwrite)?;
    store
        .delete(&JsValue::from_str(&name))
        .map_err(|e| js_message(&e))?;
    let result = transaction_done(&tx).await;
    db.close();
    result
}

/// Modlager i webbläsarens IndexedDB. Skrivningar sker i bakgrunden; ett fel kommer tillbaka
/// som [`WebModEvent::StoreFailed`] i inkorgen. `all()` svarar ur ett minnescache som fylls
/// av [`IndexedDbStore::restore`] och av varje `put`.
pub struct IndexedDbStore {
    cache: MemoryStore,
    inbox: WebInbox,
}

impl IndexedDbStore {
    /// Fungerar bara om IndexedDB går att öppna; annars `Err` (t.ex. privat läge).
    pub fn new(inbox: WebInbox) -> Result<Self, String> {
        factory()?;
        Ok(Self {
            cache: MemoryStore::default(),
            inbox,
        })
    }

    /// Läser upp alla sparade paket och lägger dem i inkorgen som `Restored`. Går det inte
    /// att öppna lagret kommer `Unavailable` i stället.
    pub fn restore(inbox: WebInbox) {
        spawn_local(async move {
            let result = match open_db().await {
                Ok(db) => {
                    let files = read_all(&db).await;
                    db.close();
                    files
                }
                Err(e) => Err(e),
            };
            match result {
                Ok(files) => inbox.push(WebModEvent::Restored(files)),
                Err(e) => inbox.push(WebModEvent::Unavailable(e)),
            }
        });
    }
}

impl ModStore for IndexedDbStore {
    fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.cache.put(name, bytes.clone())?;
        let (name, inbox) = (name.to_string(), self.inbox.clone());
        spawn_local(async move {
            if let Err(e) = write_one(name, bytes).await {
                inbox.push(WebModEvent::StoreFailed(e));
            }
        });
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.cache.remove(name)?;
        let (name, inbox) = (name.to_string(), self.inbox.clone());
        spawn_local(async move {
            if let Err(e) = delete_one(name).await {
                inbox.push(WebModEvent::StoreFailed(e));
            }
        });
        Ok(())
    }

    fn restore(&mut self, files: Vec<(String, Vec<u8>)>) {
        self.cache.restore(files);
    }

    fn all(&self) -> Vec<(String, Vec<u8>)> {
        self.cache.all()
    }
}

/// Öppnar en dold filväljare för `.pak` (flera filer). Valda filer läses och kommer som
/// `Picked`; avbryter spelaren kommer ingenting. Elementet tas bort efteråt.
pub fn pick_pak_files(inbox: WebInbox) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        inbox.push(WebModEvent::StoreFailed(
            "ingen webbsida att välja filer i".into(),
        ));
        return;
    };
    let Ok(element) = document.create_element("input") else {
        return;
    };
    let Ok(input) = element.dyn_into::<HtmlInputElement>() else {
        return;
    };
    input.set_type("file");
    input.set_accept(".pak");
    input.set_multiple(true);
    input.set_hidden(true);
    let Some(body) = document.body() else {
        return;
    };
    let _ = body.append_child(&input);

    let reader_input = input.clone();
    let on_change = Closure::once_into_js(move |_: Event| {
        let files = reader_input.files();
        let inbox = inbox.clone();
        let cleanup = reader_input.clone();
        spawn_local(async move {
            let mut picked = Vec::new();
            if let Some(list) = files {
                for i in 0..list.length() {
                    let Some(file) = list.get(i) else { continue };
                    let name = file.name();
                    if file.size() > MAX_PAK_BYTES as f64 {
                        inbox.push(WebModEvent::Rejected(format!(
                            "{name} är för stor (högst {} MiB).",
                            MAX_PAK_BYTES / (1024 * 1024)
                        )));
                        continue;
                    }
                    match JsFuture::from(file.array_buffer()).await {
                        Ok(buffer) => picked.push((name, Uint8Array::new(&buffer).to_vec())),
                        Err(e) => inbox.push(WebModEvent::StoreFailed(format!(
                            "kunde inte läsa {name}: {}",
                            js_message(&e)
                        ))),
                    }
                }
            }
            cleanup.remove();
            if !picked.is_empty() {
                inbox.push(WebModEvent::Picked(picked));
            }
        });
    });
    let cancel_input = input.clone();
    let on_cancel = Closure::once_into_js(move |_: Event| cancel_input.remove());
    let _ = input.add_event_listener_with_callback("change", on_change.unchecked_ref());
    let _ = input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref());
    input.click();
}
