//! Generell HTTP-klient, icke-blockerande: `send` startar förfrågan och `Pending::poll` ger
//! svaret när det kommit (ett anrop per frame räcker). Native körs förfrågan på en tråd, på
//! webben sköter webbläsarens `fetch` det. Statuskoder som 401 eller 500 är ett *svar*; bara
//! det att ingen kommit fram alls är ett fel. Inget spelspecifikt finns här.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn get(url: &str) -> Self {
        Self {
            method: "GET".into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// POST med JSON-text som kropp och `Content-Type: application/json`.
    pub fn post_json(url: &str, json: &str) -> Self {
        Self {
            method: "POST".into(),
            url: url.into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: json.as_bytes().to_vec(),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Ingen anslutning, timeout eller trasigt svar. Texten är för loggen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpError(pub String);

#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
mod native;
#[cfg(all(not(target_arch = "wasm32"), feature = "client"))]
pub use native::{Pending, send};

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{Pending, send};
