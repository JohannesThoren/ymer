//! `ModHost`: [`ScriptHost`] ovanpå QuickJS i wasmtime, med tids- och minnesgränser.
//!
//! Skriptvärden (`script_host.wasm`) kan inte byggas om här, så `ModHost` använder dess
//! befintliga `update_json`-ingång: en dispatcher läggs sist i skriptet och ersätter
//! `__engine_update_json`, så att nyttolasten blir `{"fn": ..., "args": ...}`.
//!
//! `load_script` i värden bygger en ny JS-runtime varje gång, så alla laddade skript
//! slås ihop till ett (i laddningsordning, delad global scope) och läses in på nytt när
//! något läggs till. Ett misslyckat `load` lämnar de tidigare skripten orörda.
//! Efter ett avbrott (bränsle eller minne) kan instansen vara halvfärdig, så den byggs om
//! och skripten läses in igen.

use anyhow::{Result, anyhow};
use wasmtime::{
    Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
    TypedFunc,
};
use wasmtime_wasi::WasiCtxBuilder;
use wasmtime_wasi::p1::{WasiP1Ctx, add_to_linker_sync};
use ymer_mod::{Limits, ScriptError, ScriptHost};

const DISPATCHER: &str = r#"
globalThis.__engine_update_json = function (payload) {
    var m = JSON.parse(payload);
    var f = globalThis[m.fn];
    if (typeof f !== 'function') return JSON.stringify({ __error: 'nofn' });
    try {
        var r = f(m.args);
        return JSON.stringify({ ok: r === undefined ? null : r });
    } catch (e) {
        return JSON.stringify({ __error: 'runtime', message: String((e && e.message) || e) });
    }
};
"#;

/// Inläsning (ny JS-runtime plus skriptets toppnivå) får minst så här mycket bränsle,
/// oavsett hur snävt ett enskilt anrop är satt.
const LOAD_FUEL_MIN: u64 = 200_000_000;

struct Data {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

struct Instanced {
    store: Store<Data>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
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
    /// Laddade skript som JavaScript, i ordning.
    sources: Vec<(String, String)>,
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
        })
    }

    fn rebuild(&mut self) -> Result<()> {
        self.inner = instantiate(&self.engine, &self.module, &self.limits)?;
        if !self.sources.is_empty() {
            let program = self.program(&self.sources);
            self.inner
                .load(&program, load_fuel(&self.limits))
                .map_err(|e| match e {
                    Failure::Script(m) => anyhow!("kunde inte läsa in skripten igen: {m}"),
                    Failure::Trap(t) => anyhow!("kunde inte läsa in skripten igen: {t}"),
                })?;
        }
        Ok(())
    }

    fn program(&self, sources: &[(String, String)]) -> String {
        let mut out = String::new();
        for (_, js) in sources {
            out.push_str(js);
            out.push('\n');
        }
        out.push_str(DISPATCHER);
        out
    }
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
        limits: StoreLimitsBuilder::new()
            .memory_size(limits.memory_bytes)
            .build(),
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
    fn put(&mut self, bytes: &[u8]) -> Result<u32, wasmtime::Error> {
        let ptr = self.alloc.call(&mut self.store, bytes.len() as u32)?;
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

fn out_of_memory(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("out of memory") || t.contains("memory.grow") || t.contains("memory limit")
}

/// Översätter ett wasmtime-avbrott: bränsle slut = tid, annars minne om meddelandet säger det.
fn classify_trap(err: &wasmtime::Error) -> ScriptError {
    if err.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
        return ScriptError::Timeout;
    }
    let text = format!("{err:?}");
    if out_of_memory(&text) {
        ScriptError::OutOfMemory
    } else {
        ScriptError::Runtime(format!("skriptmotorn avbröts: {err}"))
    }
}

impl ScriptHost for ModHost {
    fn load(&mut self, name: &str, source: &str) -> Result<(), ScriptError> {
        let js = crate::typescript_to_javascript(source, name)
            .map_err(|e| ScriptError::Load(e.to_string()))?;
        let mut next = self.sources.clone();
        next.push((name.to_string(), js));
        let program = self.program(&next);
        match self.inner.load(&program, load_fuel(&self.limits)) {
            Ok(()) => {
                self.sources = next;
                Ok(())
            }
            Err(Failure::Script(m)) => Err(ScriptError::Load(format!("{name}: {m}"))),
            Err(Failure::Trap(e)) => {
                // Instansen är inte att lita på efter ett avbrott: bygg om med de gamla skripten.
                let kind = classify_trap(&e);
                let _ = self.rebuild();
                Err(match kind {
                    ScriptError::Runtime(m) => ScriptError::Load(format!("{name}: {m}")),
                    other => other,
                })
            }
        }
    }

    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError> {
        let args: serde_json::Value =
            serde_json::from_str(args_json).map_err(|e| ScriptError::InvalidJson(e.to_string()))?;
        let payload = serde_json::json!({ "fn": function, "args": args }).to_string();
        let answer = match self.inner.call(&payload, self.limits.fuel) {
            Ok(text) => text,
            Err(Failure::Script(m)) if out_of_memory(&m) => {
                let _ = self.rebuild();
                return Err(ScriptError::OutOfMemory);
            }
            Err(Failure::Script(m)) => return Err(ScriptError::Runtime(m)),
            Err(Failure::Trap(e)) => {
                let kind = classify_trap(&e);
                let _ = self.rebuild();
                return Err(kind);
            }
        };
        let value: serde_json::Value = serde_json::from_str(&answer)
            .map_err(|e| ScriptError::InvalidJson(format!("svaret från skriptet: {e}")))?;
        match value.get("__error").and_then(|v| v.as_str()) {
            Some("nofn") => Err(ScriptError::NoSuchFunction(function.to_string())),
            Some(_) => {
                let m = value
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("okänt fel");
                if out_of_memory(m) {
                    let _ = self.rebuild();
                    Err(ScriptError::OutOfMemory)
                } else {
                    Err(ScriptError::Runtime(m.to_string()))
                }
            }
            None => Ok(value
                .get("ok")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".to_string())),
        }
    }
}
