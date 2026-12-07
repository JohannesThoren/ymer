//! Gräns mot wasm-motorn. Inget wasmtime-typer lämnar den här modulen.

use anyhow::{Result, anyhow, bail};
use wasmtime::{
    Caller, Config, Engine, Extern, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

use crate::host::{HostApi, NoHost};
use crate::module::{Limits, LogMessage};

/// Det modulen behöver av en wasm-motor. Varje anrop får en egen bränslebudget.
pub(crate) trait Guest {
    fn abi_version(&mut self) -> Result<u32>;
    fn alloc(&mut self, len: u32) -> Result<u32>;
    fn dealloc(&mut self, ptr: u32, len: u32) -> Result<()>;
    fn describe(&mut self) -> Result<u64>;
    fn run_system(&mut self, id: u32, dt: f32, ptr: u32, len: u32) -> Result<u64>;
    /// Finns den valfria exporten `ymer_ui`?
    fn has_ui(&self) -> bool;
    /// Anropar `ymer_ui`. Får bara anropas när `has_ui` är sant.
    fn run_ui(&mut self, dt: f32, ptr: u32, len: u32) -> Result<u64>;
    fn write_memory(&mut self, ptr: u32, data: &[u8]) -> Result<()>;
    fn read_memory(&mut self, ptr: u32, len: u32) -> Result<Vec<u8>>;
    fn take_logs(&mut self) -> Vec<LogMessage>;
    fn set_host(&mut self, host: Box<dyn HostApi>);
}

struct Host {
    logs: Vec<LogMessage>,
    api: Box<dyn HostApi>,
    limits: StoreLimits,
}

pub(crate) struct WasmtimeGuest {
    store: Store<Host>,
    fuel: u64,
    memory: Memory,
    f_version: TypedFunc<(), u32>,
    f_alloc: TypedFunc<u32, u32>,
    f_dealloc: TypedFunc<(u32, u32), ()>,
    f_describe: TypedFunc<(), u64>,
    f_run: TypedFunc<(u32, f32, u32, u32), u64>,
    /// Valfri: moduler utan gränssnitt saknar `ymer_ui`.
    f_ui: Option<TypedFunc<(f32, u32, u32), u64>>,
}

const MAX_LOG_BYTES: usize = 8192;

impl WasmtimeGuest {
    pub(crate) fn new(wasm: &[u8], limits: &Limits) -> Result<Self> {
        let mut cfg = Config::new();
        cfg.consume_fuel(true);
        let engine = Engine::new(&cfg).map_err(|e| wt(e, "motor"))?;
        let module =
            Module::new(&engine, wasm).map_err(|e| wt(e, "kunde inte kompilera modulen"))?;
        let mut linker: Linker<Host> = Linker::new(&engine);
        linker
            .func_wrap(
                "ymer",
                "log",
                |mut caller: Caller<'_, Host>, level: u32, ptr: u32, len: u32| {
                    let text = match caller.get_export("memory") {
                        Some(Extern::Memory(m)) => {
                            let len = (len as usize).min(MAX_LOG_BYTES);
                            let start = ptr as usize;
                            m.data(&caller)
                                .get(start..start.saturating_add(len))
                                .map(|b| String::from_utf8_lossy(b).into_owned())
                                .unwrap_or_else(|| "<ogiltigt loggmeddelande>".into())
                        }
                        _ => "<modulen saknar memory>".into(),
                    };
                    caller.data_mut().logs.push(LogMessage { level, text });
                },
            )
            .map_err(|e| wt(e, "linker"))?;
        link_host_api(&mut linker)?;
        let host = Host {
            logs: Vec::new(),
            api: Box::new(NoHost),
            limits: StoreLimitsBuilder::new()
                .memory_size(limits.max_memory_bytes)
                .build(),
        };
        let mut store = Store::new(&engine, host);
        store.limiter(|h| &mut h.limits);
        store.set_fuel(limits.fuel).map_err(|e| wt(e, "set_fuel"))?;
        let instance: Instance = linker.instantiate(&mut store, &module).map_err(|e| {
            wt(
                e,
                "kunde inte instansiera modulen (saknas importer eller fastnade start?)",
            )
        })?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| anyhow!("modulen exporterar inte `memory`"))?;
        let f_version = export(&instance, &mut store, "ymer_abi_version")?;
        let f_alloc = export(&instance, &mut store, "alloc")?;
        let f_dealloc = export(&instance, &mut store, "dealloc")?;
        let f_describe = export(&instance, &mut store, "ymer_describe")?;
        let f_run = export(&instance, &mut store, "ymer_run_system")?;
        let f_ui = if instance.get_export(&mut store, "ymer_ui").is_some() {
            Some(export(&instance, &mut store, "ymer_ui")?)
        } else {
            None
        };
        Ok(Self {
            store,
            fuel: limits.fuel,
            memory,
            f_version,
            f_alloc,
            f_dealloc,
            f_describe,
            f_run,
            f_ui,
        })
    }

    fn refuel(&mut self) -> Result<()> {
        self.store
            .set_fuel(self.fuel)
            .map_err(|e| wt(e, "set_fuel"))
    }
}

/// ABI v2: tid, slump, tangentbord och mus. Alla anrop går till `Host::api`.
fn link_host_api(linker: &mut Linker<Host>) -> Result<()> {
    let r: wasmtime::Result<()> = (|| {
        linker.func_wrap("ymer", "time_seconds", |c: Caller<'_, Host>| -> f64 {
            c.data().api.time_seconds()
        })?;
        linker.func_wrap("ymer", "delta_seconds", |c: Caller<'_, Host>| -> f32 {
            c.data().api.delta_seconds()
        })?;
        linker.func_wrap("ymer", "random_u32", |mut c: Caller<'_, Host>| -> u32 {
            c.data_mut().api.random_u32()
        })?;
        linker.func_wrap("ymer", "key_down", |c: Caller<'_, Host>, code: u32| -> u32 {
            u32::from(c.data().api.key_down(code))
        })?;
        linker.func_wrap("ymer", "key_pressed", |c: Caller<'_, Host>, code: u32| -> u32 {
            u32::from(c.data().api.key_pressed(code))
        })?;
        linker.func_wrap("ymer", "mouse_down", |c: Caller<'_, Host>, b: u32| -> u32 {
            u32::from(c.data().api.mouse_down(b))
        })?;
        linker.func_wrap(
            "ymer",
            "mouse_position",
            |mut c: Caller<'_, Host>, out: u32| -> wasmtime::Result<()> {
                let [x, y] = c.data().api.mouse_position();
                let mut bytes = [0u8; 8];
                bytes[..4].copy_from_slice(&x.to_le_bytes());
                bytes[4..].copy_from_slice(&y.to_le_bytes());
                let Some(Extern::Memory(m)) = c.get_export("memory") else {
                    return Err(wasmtime::Error::msg("mouse_position: modulen saknar memory"));
                };
                let start = out as usize;
                match m.data_mut(&mut c).get_mut(start..start.saturating_add(8)) {
                    Some(dst) => {
                        dst.copy_from_slice(&bytes);
                        Ok(())
                    }
                    None => Err(wasmtime::Error::msg(format!(
                        "mouse_position: pekaren {out} ligger utanför modulens minne"
                    ))),
                }
            },
        )?;
        Ok(())
    })();
    r.map_err(|e| wt(e, "linker"))
}

fn export<P, R>(inst: &Instance, store: &mut Store<Host>, name: &str) -> Result<TypedFunc<P, R>>
where
    P: wasmtime::WasmParams,
    R: wasmtime::WasmResults,
{
    inst.get_typed_func(&mut *store, name).map_err(|e| {
        wt(
            e,
            &format!("modulen saknar export `{name}` med rätt signatur"),
        )
    })
}

fn wt(e: wasmtime::Error, what: &str) -> anyhow::Error {
    anyhow!("{what}: {e:#}")
}

fn trap_context(e: wasmtime::Error, what: &str) -> anyhow::Error {
    if matches!(
        e.downcast_ref::<wasmtime::Trap>(),
        Some(wasmtime::Trap::OutOfFuel)
    ) {
        anyhow!("{what}: bränslet tog slut (gränsen för anropet överskreds)")
    } else {
        anyhow!("{what}: modulen kraschade (trap): {e:#}")
    }
}

impl Guest for WasmtimeGuest {
    fn abi_version(&mut self) -> Result<u32> {
        self.refuel()?;
        self.f_version
            .call(&mut self.store, ())
            .map_err(|e| trap_context(e, "ymer_abi_version"))
    }

    fn alloc(&mut self, len: u32) -> Result<u32> {
        self.refuel()?;
        self.f_alloc
            .call(&mut self.store, len)
            .map_err(|e| trap_context(e, "alloc"))
    }

    fn dealloc(&mut self, ptr: u32, len: u32) -> Result<()> {
        self.refuel()?;
        self.f_dealloc
            .call(&mut self.store, (ptr, len))
            .map_err(|e| trap_context(e, "dealloc"))
    }

    fn describe(&mut self) -> Result<u64> {
        self.refuel()?;
        self.f_describe
            .call(&mut self.store, ())
            .map_err(|e| trap_context(e, "ymer_describe"))
    }

    fn run_system(&mut self, id: u32, dt: f32, ptr: u32, len: u32) -> Result<u64> {
        self.refuel()?;
        self.f_run
            .call(&mut self.store, (id, dt, ptr, len))
            .map_err(|e| trap_context(e, "ymer_run_system"))
    }

    fn has_ui(&self) -> bool {
        self.f_ui.is_some()
    }

    fn run_ui(&mut self, dt: f32, ptr: u32, len: u32) -> Result<u64> {
        self.refuel()?;
        let f = self
            .f_ui
            .as_ref()
            .ok_or_else(|| anyhow!("modulen saknar export `ymer_ui`"))?;
        f.call(&mut self.store, (dt, ptr, len))
            .map_err(|e| trap_context(e, "ymer_ui"))
    }

    fn write_memory(&mut self, ptr: u32, data: &[u8]) -> Result<()> {
        let start = ptr as usize;
        let end = start.checked_add(data.len());
        match end.and_then(|end| self.memory.data_mut(&mut self.store).get_mut(start..end)) {
            Some(dst) => {
                dst.copy_from_slice(data);
                Ok(())
            }
            None => bail!("alloc gav ptr {ptr} som inte rymmer {} bytes", data.len()),
        }
    }

    fn read_memory(&mut self, ptr: u32, len: u32) -> Result<Vec<u8>> {
        let start = ptr as usize;
        match self
            .memory
            .data(&self.store)
            .get(start..start.saturating_add(len as usize))
        {
            Some(src) => Ok(src.to_vec()),
            None => bail!("modulen pekar utanför sitt minne (ptr {ptr}, len {len})"),
        }
    }

    fn take_logs(&mut self) -> Vec<LogMessage> {
        std::mem::take(&mut self.store.data_mut().logs)
    }

    fn set_host(&mut self, host: Box<dyn HostApi>) {
        self.store.data_mut().api = host;
    }
}
