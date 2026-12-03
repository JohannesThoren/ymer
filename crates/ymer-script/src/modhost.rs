//! `ModHost`: [`ScriptHost`] ovanpå QuickJS i wasmtime, med tids- och minnesgränser.
//!
//! Skriptvärden (`script_host.wasm`) kan inte byggas om här, så `ModHost` använder dess
//! befintliga `update_json`-ingång: en dispatcher läggs sist i skriptet och ersätter
//! `__engine_update_json`, så att nyttolasten blir `{"fn": ..., "args": ...}`.
//!
//! `load_script` i värden bygger en ny JS-runtime varje gång. Alla laddade skript slås
//! därför ihop till ett program och läses in på nytt när något läggs till eller byts ut
//! (samma namn ersätter det gamla). Varje skript ligger i en egen scope, så toppnivånamn
//! krockar inte, och bara det som `export`erats går att anropa.
//!
//! **Varje lyckad `load` nollställer allt globalt tillstånd i alla skript** och kör om
//! deras toppnivåkod: ladda alla skript före det första `call`.
//!
//! Efter ett avbrott (bränsle eller minne) kan instansen vara halvfärdig, så den byggs om
//! och skripten läses in igen (tillståndet nollställs då). Misslyckas ombyggnaden är värden
//! trasig och försöker bygga om vid nästa anrop. Efter `MAX_CONSECUTIVE_TRAPS` avbrott i
//! rad stängs värden av, så att ett trasigt skript inte kan äta tid för alltid.

use anyhow::{Result, anyhow};
use wasmtime::{
    Config, Engine, Instance, Linker, Memory, Module, ResourceLimiter, Store, Trap, TypedFunc,
};
use wasmtime_wasi::WasiCtxBuilder;
use wasmtime_wasi::p1::{WasiP1Ctx, add_to_linker_sync};
use ymer_mod::{Limits, ScriptError, ScriptHost};

const PRELUDE: &str = "var __exports = Object.create(null);\n";

const DISPATCHER: &str = r#"
globalThis.__engine_update_json = function (payload) {
    try {
        var m = JSON.parse(payload);
        var f = __exports[m.fn];
        if (typeof f !== 'function') return '{"__error":"nofn"}';
        var r = f(m.args);
        return JSON.stringify({ ok: r === undefined ? null : r });
    } catch (e) {
        if (typeof InternalError !== 'undefined' && e instanceof InternalError
            && /out of memory/i.test(String(e.message))) {
            return '{"__error":"oom"}';
        }
        return JSON.stringify({ __error: 'runtime', message: String((e && e.message) || e) });
    }
};
"#;

/// Så många avbrott (tid eller minne) i rad stänger av värden.
const MAX_CONSECUTIVE_TRAPS: u32 = 5;
/// Längsta felmeddelande från skriptet som skickas vidare.
const MAX_MESSAGE_CHARS: usize = 300;

/// Inläsning (ny JS-runtime plus skriptets toppnivå) får minst så här mycket bränsle,
/// oavsett hur snävt ett enskilt anrop är satt.
const LOAD_FUEL_MIN: u64 = 200_000_000;

/// Minnestak som också minns att en tillväxt nekats: så känns minnesslut igen säkert,
/// vilket ett wasm-avbrott eller ett QuickJS-undantag inte säger i sig.
struct Limiter {
    max_bytes: usize,
    denied: bool,
}

impl ResourceLimiter for Limiter {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.max_bytes {
            self.denied = true;
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 1_000_000)
    }
}

struct Data {
    wasi: WasiP1Ctx,
    limits: Limiter,
}

struct Instanced {
    store: Store<Data>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    /// En återanvänd buffert i gästen (pekare, kapacitet). `alloc` i värden frigörs aldrig,
    /// så en ny buffert per anrop skulle fylla minnet.
    buffer: Option<(u32, u32)>,
    load_script: TypedFunc<(u32, u32), i32>,
    update_json: TypedFunc<(u32, u32), i32>,
    error_ptr: TypedFunc<(), u32>,
    error_len: TypedFunc<(), u32>,
    result_ptr: TypedFunc<(), u32>,
    result_len: TypedFunc<(), u32>,
}

pub struct ModHost {
    engine: Engine,
    module: Module,
    limits: Limits,
    inner: Instanced,
    /// Laddade skript (namn, inslagen JavaScript), i ordning.
    sources: Vec<(String, String)>,
    /// Satt när en ombyggnad misslyckats: instansen saknar då skripten.
    broken: Option<String>,
    traps: u32,
    disabled: bool,
}

impl ModHost {
    /// `wasm` är innehållet i `script_host.wasm`.
    pub fn new(wasm: &[u8], limits: Limits) -> Result<ModHost> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config).map_err(|e| anyhow!("kunde inte skapa motorn: {e}"))?;
        let module = Module::new(&engine, wasm)
            .map_err(|e| anyhow!("kunde inte ladda skriptmodulen: {e}"))?;
        let inner = instantiate(&engine, &module, &limits)?;
        Ok(ModHost {
            engine,
            module,
            limits,
            inner,
            sources: Vec::new(),
            broken: None,
            traps: 0,
            disabled: false,
        })
    }

    fn rebuild(&mut self) -> Result<()> {
        self.inner = instantiate(&self.engine, &self.module, &self.limits)?;
        if !self.sources.is_empty() {
            let program = program(&self.sources);
            self.inner
                .load(&program, load_fuel(&self.limits))
                .map_err(|e| match e {
                    Failure::Script(m) => anyhow!("kunde inte läsa in skripten igen: {m}"),
                    Failure::Trap(t) => anyhow!("kunde inte läsa in skripten igen: {t}"),
                })?;
        }
        Ok(())
    }

    /// Bygger om efter ett avbrott och minns om det misslyckades.
    fn reset_instance(&mut self) {
        self.broken = self.rebuild().err().map(|e| e.to_string());
    }

    fn note_trap(&mut self) {
        self.traps += 1;
        if self.traps >= MAX_CONSECUTIVE_TRAPS {
            self.disabled = true;
        }
    }

    /// Kontrollerar att värden går att använda; försöker bygga om en trasig instans.
    fn ready(&mut self) -> Result<(), ScriptError> {
        if self.disabled {
            return Err(ScriptError::Runtime(
                "skriptet är avstängt efter upprepade fel".into(),
            ));
        }
        if let Some(why) = self.broken.clone() {
            self.reset_instance();
            if let Some(again) = self.broken.clone() {
                self.note_trap();
                return Err(ScriptError::Runtime(format!(
                    "skriptvärden är trasig: {again} (först: {why})"
                )));
            }
        }
        Ok(())
    }

    /// Minnet är (nästan) fullt. Det är så minnesslut känns igen, eftersom felet annars
    /// bara syns som ett allmänt QuickJS-undantag eller ett wasm-avbrott.
    fn memory_exhausted(&self) -> bool {
        if self.inner.store.data().limits.denied {
            return true;
        }
        let used = self.inner.memory.data_size(&self.inner.store) as u64;
        used.saturating_mul(10) >= (self.limits.memory_bytes as u64).saturating_mul(9)
    }

    fn classify(&self, err: &wasmtime::Error) -> ScriptError {
        if err.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
            ScriptError::Timeout
        } else if self.memory_exhausted() {
            ScriptError::OutOfMemory
        } else {
            ScriptError::Runtime(format!("skriptmotorn avbröts: {}", short(&err.to_string())))
        }
    }
}

/// Första raden, begränsad: ett wasm-avbrott bär annars med sig en hel bakspårning.
fn short(message: &str) -> String {
    let line = message.lines().next().unwrap_or("");
    line.chars().take(MAX_MESSAGE_CHARS).collect()
}

/// Slår in ett skript i en egen scope och släpper bara ut det som exporterats.
fn wrap(js: &str, exports: &[(String, String)]) -> String {
    let mut out = String::from("(function () {\n");
    out.push_str(js);
    out.push('\n');
    for (local, exported) in exports {
        out.push_str(&format!("__exports[{exported:?}] = {local};\n"));
    }
    out.push_str("})();");
    out
}

fn program(sources: &[(String, String)]) -> String {
    let mut out = String::from(PRELUDE);
    for (_, js) in sources {
        out.push_str(js);
        out.push('\n');
    }
    out.push_str(DISPATCHER);
    out
}

fn instantiate(engine: &Engine, module: &Module, limits: &Limits) -> Result<Instanced> {
    let mut linker: Linker<Data> = Linker::new(engine);
    add_to_linker_sync(&mut linker, |d: &mut Data| &mut d.wasi)
        .map_err(|e| anyhow!("kunde inte koppla WASI: {e}"))?;
    let data = Data {
        wasi: WasiCtxBuilder::new()
            .inherit_stdout()
            .inherit_stderr()
            .build_p1(),
        limits: Limiter {
            max_bytes: limits.memory_bytes,
            denied: false,
        },
    };
    let mut store = Store::new(engine, data);
    store.limiter(|d| &mut d.limits);
    // Instansieringen och värdens egen start får en rejäl budget; skriptets gräns gäller per anrop.
    store
        .set_fuel(u64::MAX / 2)
        .map_err(|e| anyhow!("bränsle: {e}"))?;
    let instance: Instance = linker
        .instantiate(&mut store, module)
        .map_err(|e| anyhow!("kunde inte starta skriptmodulen: {e}"))?;
    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or_else(|| anyhow!("modulen exporterar inget minne"))?;
    let get = |e: wasmtime::Error| anyhow!("saknad export: {e}");
    Ok(Instanced {
        alloc: instance.get_typed_func(&mut store, "alloc").map_err(get)?,
        buffer: None,
        load_script: instance
            .get_typed_func(&mut store, "load_script")
            .map_err(get)?,
        update_json: instance
            .get_typed_func(&mut store, "update_json")
            .map_err(get)?,
        error_ptr: instance
            .get_typed_func(&mut store, "error_ptr")
            .map_err(get)?,
        error_len: instance
            .get_typed_func(&mut store, "error_len")
            .map_err(get)?,
        result_ptr: instance
            .get_typed_func(&mut store, "result_ptr")
            .map_err(get)?,
        result_len: instance
            .get_typed_func(&mut store, "result_len")
            .map_err(get)?,
        store,
        memory,
    })
}

/// Hur ett anrop i värden gick.
enum Failure {
    Script(String),
    Trap(wasmtime::Error),
}

impl Instanced {
    /// Skriver `bytes` i den återanvända bufferten (växer, med dubblering, vid behov).
    fn put(&mut self, bytes: &[u8]) -> Result<u32, wasmtime::Error> {
        let need = bytes.len() as u32;
        let ptr = match self.buffer {
            Some((ptr, cap)) if cap >= need => ptr,
            old => {
                let cap = need
                    .max(old.map_or(0, |(_, c)| c.saturating_mul(2)))
                    .max(4096);
                let ptr = self.alloc.call(&mut self.store, cap)?;
                self.buffer = Some((ptr, cap));
                ptr
            }
        };
        self.memory.write(&mut self.store, ptr as usize, bytes)?;
        Ok(ptr)
    }

    fn error_text(&mut self) -> Result<String, wasmtime::Error> {
        let ptr = self.error_ptr.call(&mut self.store, ())?;
        let len = self.error_len.call(&mut self.store, ())?;
        let mut bytes = vec![0u8; len as usize];
        self.memory.read(&self.store, ptr as usize, &mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn result_text(&mut self) -> Result<String, wasmtime::Error> {
        let ptr = self.result_ptr.call(&mut self.store, ())?;
        let len = self.result_len.call(&mut self.store, ())?;
        let mut bytes = vec![0u8; len as usize];
        self.memory.read(&self.store, ptr as usize, &mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn load(&mut self, program: &str, fuel: u64) -> Result<(), Failure> {
        self.store.data_mut().limits.denied = false;
        self.store.set_fuel(fuel).map_err(Failure::Trap)?;
        let ptr = self.put(program.as_bytes()).map_err(Failure::Trap)?;
        let status = self
            .load_script
            .call(&mut self.store, (ptr, program.len() as u32))
            .map_err(Failure::Trap)?;
        if status != 0 {
            return Err(Failure::Script(self.error_text().map_err(Failure::Trap)?));
        }
        Ok(())
    }

    fn call(&mut self, payload: &str, fuel: u64) -> Result<String, Failure> {
        self.store.data_mut().limits.denied = false;
        self.store.set_fuel(fuel).map_err(Failure::Trap)?;
        let ptr = self.put(payload.as_bytes()).map_err(Failure::Trap)?;
        let status = self
            .update_json
            .call(&mut self.store, (ptr, payload.len() as u32))
            .map_err(Failure::Trap)?;
        if status != 0 {
            return Err(Failure::Script(self.error_text().map_err(Failure::Trap)?));
        }
        self.result_text().map_err(Failure::Trap)
    }
}

fn load_fuel(limits: &Limits) -> u64 {
    limits.fuel.max(LOAD_FUEL_MIN)
}

impl ScriptHost for ModHost {
    fn load(&mut self, name: &str, source: &str) -> Result<(), ScriptError> {
        self.ready()?;
        let (js, exports) = ymer_ts::typescript_module(source, name)
            .map_err(|e| ScriptError::Load(e.to_string()))?;
        let wrapped = wrap(&js, &exports);
        let mut next = self.sources.clone();
        match next.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = wrapped,
            None => next.push((name.to_string(), wrapped)),
        }
        match self.inner.load(&program(&next), load_fuel(&self.limits)) {
            Ok(()) => {
                self.sources = next;
                Ok(())
            }
            Err(failure) => {
                // Värdens runtime byts redan innan skriptet körs: bygg om med de gamla skripten.
                let error = match failure {
                    Failure::Script(m) if self.memory_exhausted() => {
                        let _ = m;
                        ScriptError::OutOfMemory
                    }
                    Failure::Script(m) => ScriptError::Load(format!("{name}: {}", short(&m))),
                    Failure::Trap(e) => {
                        self.note_trap();
                        match self.classify(&e) {
                            ScriptError::Runtime(m) => ScriptError::Load(format!("{name}: {m}")),
                            other => other,
                        }
                    }
                };
                self.reset_instance();
                Err(error)
            }
        }
    }

    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError> {
        let args: serde_json::Value =
            serde_json::from_str(args_json).map_err(|e| ScriptError::InvalidJson(e.to_string()))?;
        self.ready()?;
        if self.sources.is_empty() {
            return Err(ScriptError::NoSuchFunction(function.to_string()));
        }
        let payload = serde_json::json!({ "fn": function, "args": args }).to_string();
        let answer = match self.inner.call(&payload, self.limits.fuel) {
            Ok(text) => text,
            Err(Failure::Script(m)) => {
                if self.memory_exhausted() {
                    self.note_trap();
                    self.reset_instance();
                    return Err(ScriptError::OutOfMemory);
                }
                return Err(ScriptError::Runtime(short(&m)));
            }
            Err(Failure::Trap(e)) => {
                let kind = self.classify(&e);
                self.note_trap();
                self.reset_instance();
                return Err(kind);
            }
        };
        let value: serde_json::Value = serde_json::from_str(&answer)
            .map_err(|e| ScriptError::InvalidJson(format!("svaret från skriptet: {e}")))?;
        match value.get("__error").and_then(|v| v.as_str()) {
            Some("nofn") => Err(ScriptError::NoSuchFunction(function.to_string())),
            Some("oom") => {
                self.note_trap();
                self.reset_instance();
                Err(ScriptError::OutOfMemory)
            }
            Some(_) => {
                let m = value
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("okänt fel");
                self.traps = 0;
                Err(ScriptError::Runtime(short(m)))
            }
            None => {
                self.traps = 0;
                Ok(value
                    .get("ok")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "null".to_string()))
            }
        }
    }
}
