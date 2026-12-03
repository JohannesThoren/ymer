//! `WebModHost`: [`ScriptHost`] för webbläsaren, ovanpå webbläsarens egen JS-motor.
//!
//! Samma kontrakt som `ModHost` (native, QuickJS i wasmtime): JSON in och ut, bara det som
//! `export`erats går att anropa, varje skript har egen scope, samma namn ersätter det gamla
//! och **varje lyckad `load` kör om toppnivåkoden i alla skript** (tillståndet nollställs).
//! TypeScript strippas med `ymer-ts`.
//!
//! **Skillnader mot native, medvetna:**
//! - Ingen bränsle- eller minnesgräns och ingen tidsgräns: `ScriptHost::call` är synkron och
//!   huvudtråden kan inte vänta på en Worker, så ett skript som hänger fryser fliken.
//!   `Limits` används därför inte. Mods ska följa med spelet och alla spelare kör samma mod,
//!   så skriptet har samma förtroende som spelkoden. Askr begränsar ändå tiden per bildruta.
//! - Isolering är bästa möjliga, inte en säkerhetsgräns: skriptet körs i en funktion där
//!   `fetch`, `document`, `window`, `globalThis`, `self`, `eval`, `Function`, `XMLHttpRequest`,
//!   `WebSocket`, `Worker`, `localStorage` och `indexedDB` är skuggade till `undefined`.
//!   Den som vill ta sig ut kommer ut (t.ex. via `(function(){}).constructor`).
//! - Kräver att sidan tillåter `new Function` (ingen CSP utan `unsafe-eval`).
#![cfg(target_arch = "wasm32")]

use js_sys::{Function, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use ymer_mod::{ScriptError, ScriptHost};

/// Globaler som skuggas (parameternamn i skriptets omslag).
const SHADOWED: &[&str] = &[
    "fetch",
    "document",
    "window",
    "globalThis",
    "self",
    "eval",
    "Function",
    "XMLHttpRequest",
    "WebSocket",
    "Worker",
    "localStorage",
    "indexedDB",
];

/// Längsta felmeddelande från skriptet som skickas vidare.
const MAX_MESSAGE_CHARS: usize = 300;

// SAFETY: wasm32-unknown-unknown kör en enda tråd (utan `atomics`), så JS-värdena nås aldrig
// från en annan tråd. Behövs för att värden ska kunna ligga i en bevy-resurs (`Send + Sync`).
unsafe impl Send for WebModHost {}

struct Script {
    name: String,
    code: String,
    exports: Vec<(String, String)>,
}

#[derive(Default)]
pub struct WebModHost {
    scripts: Vec<Script>,
    /// Objektet med de exporterade funktionerna, byggt av alla skript.
    exports: Option<Object>,
    this: Object,
}

impl WebModHost {
    pub fn new() -> WebModHost {
        WebModHost {
            scripts: Vec::new(),
            exports: None,
            this: Object::new(),
        }
    }

    /// Kör alla skript och samlar deras exporter. Ger det nya exportobjektet.
    fn build(&self, scripts: &[Script]) -> Result<Object, ScriptError> {
        let exports = Object::new();
        for script in scripts {
            let mut body = script.code.clone();
            body.push('\n');
            for (local, exported) in &script.exports {
                body.push_str(&format!("__x[{exported:?}] = {local};\n"));
            }
            let params = format!("__x,{}", SHADOWED.join(","));
            let wrapper = Function::new_with_args(&params, &body);
            let args = js_sys::Array::new();
            args.push(&exports);
            for _ in SHADOWED {
                args.push(&JsValue::UNDEFINED);
            }
            wrapper
                .apply(&self.this, &args)
                .map_err(|e| ScriptError::Load(format!("{}: {}", script.name, message_of(&e))))?;
        }
        Ok(exports)
    }
}

fn message_of(e: &JsValue) -> String {
    let text = Reflect::get(e, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "okänt fel".to_string());
    text.chars().take(MAX_MESSAGE_CHARS).collect()
}

impl ScriptHost for WebModHost {
    fn load(&mut self, name: &str, source: &str) -> Result<(), ScriptError> {
        let (code, exports) = ymer_ts::typescript_module(source, name)
            .map_err(|e| ScriptError::Load(e.to_string()))?;
        let script = Script {
            name: name.to_string(),
            code,
            exports,
        };
        // Bygg på en kopia: ett fel lämnar de redan inlästa skripten orörda.
        let mut next: Vec<Script> = Vec::with_capacity(self.scripts.len() + 1);
        let mut placed = false;
        for old in &self.scripts {
            if old.name == name {
                next.push(Script {
                    name: script.name.clone(),
                    code: script.code.clone(),
                    exports: script.exports.clone(),
                });
                placed = true;
            } else {
                next.push(Script {
                    name: old.name.clone(),
                    code: old.code.clone(),
                    exports: old.exports.clone(),
                });
            }
        }
        if !placed {
            next.push(script);
        }
        let exports = self.build(&next)?;
        self.scripts = next;
        self.exports = Some(exports);
        Ok(())
    }

    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError> {
        let args =
            js_sys::JSON::parse(args_json).map_err(|e| ScriptError::InvalidJson(message_of(&e)))?;
        let missing = || ScriptError::NoSuchFunction(function.to_string());
        let exports = self.exports.as_ref().ok_or_else(missing)?;
        let f = Reflect::get(exports, &function.into()).map_err(|_| missing())?;
        let f: Function = f.dyn_into().map_err(|_| missing())?;
        let result = f
            .call1(&self.this, &args)
            .map_err(|e| ScriptError::Runtime(message_of(&e)))?;
        if result.is_undefined() {
            return Ok("null".to_string());
        }
        let text = js_sys::JSON::stringify(&result).map_err(|e| {
            ScriptError::InvalidJson(format!("svaret från skriptet: {}", message_of(&e)))
        })?;
        Ok(text.as_string().unwrap_or_else(|| "null".to_string()))
    }
}
