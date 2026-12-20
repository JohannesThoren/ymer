//! wasmi-motorn: ren Rust-tolk, för plattformar utan JIT (3DS). Inga wasmi-typer lämnar den här
//! modulen. Samma värdfunktioner som wasmtime (`host_fns.rs`).
//!
//! Skillnader mot wasmtime (se `docs/abi.md`, "Engines"): bränslet mäts med wasmi:s kostnader
//! (ungefär en enhet per instruktion, men inte exakt som wasmtime), och i lat läge
//! (`CompilationMode::LazyTranslation`) räknas översättningen av en funktion första gången den
//! anropas inte som bränsle men tar tid. Traps, minnesgränser och ABI är desamma.

use anyhow::{Result, anyhow, bail};
use wasmi::{
    Caller, CompilationMode, Config, Engine, Extern, Instance, Linker, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, TypedFunc,
};

use super::Guest;
use crate::host::{HostApi, NoHost};
use crate::module::{Limits, LogMessage};

type WResult<T> = Result<T, wasmi::Error>;

fn werr(message: impl Into<String>) -> wasmi::Error {
    wasmi::Error::new(message.into())
}

fn out_of_fuel() -> wasmi::Error {
    wasmi::TrapCode::OutOfFuel.into()
}

include!("host_fns.rs");

pub(crate) struct WasmiGuest {
    store: Store<Host>,
    fuel: u64,
    /// Förbrukat bränsle i tidigare anrop (se `Guest::fuel_spent`).
    spent: u64,
    memory: Memory,
    f_version: TypedFunc<(), u32>,
    f_alloc: TypedFunc<u32, u32>,
    f_dealloc: TypedFunc<(u32, u32), ()>,
    f_describe: TypedFunc<(), u64>,
    f_run: TypedFunc<(u32, f32, u32, u32), u64>,
    /// Valfri: moduler utan gränssnitt saknar `ymer_ui`.
    f_ui: Option<TypedFunc<(f32, u32, u32), u64>>,
    /// Valfri (E-8): `ymer_spawned(token, entity)`.
    f_spawned: Option<TypedFunc<(u32, u32), ()>>,
}

impl WasmiGuest {
    /// `lazy`: översätt varje funktion första gången den anropas i stället för vid laddning.
    pub(crate) fn new(wasm: &[u8], limits: &Limits, lazy: bool) -> Result<Self> {
        let mut cfg = Config::default();
        cfg.consume_fuel(true);
        cfg.compilation_mode(if lazy {
            CompilationMode::LazyTranslation
        } else {
            CompilationMode::Eager
        });
        let engine = Engine::new(&cfg);
        let module =
            Module::new(&engine, wasm).map_err(|e| wt(e, "kunde inte kompilera modulen"))?;
        let mut linker: Linker<Host> = Linker::new(&engine);
        link_log(&mut linker).map_err(|e| wt(e, "linker"))?;
        link_host_api(&mut linker)?;
        let host = Host {
            logs: Vec::new(),
            logs_dropped: 0,
            api: Box::new(NoHost),
            limits: StoreLimitsBuilder::new()
                .memory_size(limits.max_memory_bytes)
                .memories(1)
                .tables(4)
                .table_elements(100_000)
                .instances(1)
                .build(),
        };
        let mut store = Store::new(&engine, host);
        store.limiter(|h| &mut h.limits);
        store.set_fuel(limits.fuel).map_err(|e| wt(e, "set_fuel"))?;
        let instance: Instance =
            linker
                .instantiate_and_start(&mut store, &module)
                .map_err(|e| {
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
        let f_spawned = if instance.get_export(&mut store, "ymer_spawned").is_some() {
            Some(export(&instance, &mut store, "ymer_spawned")?)
        } else {
            None
        };
        Ok(Self {
            store,
            fuel: limits.fuel,
            spent: 0,
            memory,
            f_version,
            f_alloc,
            f_dealloc,
            f_describe,
            f_run,
            f_ui,
            f_spawned,
        })
    }

    fn refuel(&mut self) -> Result<()> {
        self.spent += self
            .fuel
            .saturating_sub(self.store.get_fuel().unwrap_or(self.fuel));
        self.store
            .set_fuel(self.fuel)
            .map_err(|e| wt(e, "set_fuel"))
    }
}

fn export<P, R>(inst: &Instance, store: &mut Store<Host>, name: &str) -> Result<TypedFunc<P, R>>
where
    P: wasmi::WasmParams,
    R: wasmi::WasmResults,
{
    inst.get_typed_func(&mut *store, name).map_err(|e| {
        wt(
            e,
            &format!("modulen saknar export `{name}` med rätt signatur"),
        )
    })
}

fn wt(e: impl std::fmt::Display, what: &str) -> anyhow::Error {
    anyhow!("{what}: {e:#}")
}

fn trap_context(e: wasmi::Error, what: &str) -> anyhow::Error {
    if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
        anyhow!("{what}: bränslet tog slut (gränsen för anropet överskreds)")
    } else {
        anyhow!("{what}: modulen kraschade (trap): {e:#}")
    }
}

impl Guest for WasmiGuest {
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

    fn has_spawned(&self) -> bool {
        self.f_spawned.is_some()
    }

    fn spawned(&mut self, token: u32, entity: u32) -> Result<()> {
        self.refuel()?;
        let f = self
            .f_spawned
            .as_ref()
            .ok_or_else(|| anyhow!("modulen saknar export `ymer_spawned`"))?;
        f.call(&mut self.store, (token, entity))
            .map_err(|e| trap_context(e, "ymer_spawned"))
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
        let data = self.store.data_mut();
        let mut logs = std::mem::take(&mut data.logs);
        let dropped = std::mem::take(&mut data.logs_dropped);
        if dropped > 0 {
            logs.push(LogMessage {
                level: 1,
                text: format!("{dropped} loggmeddelanden kastades (gräns {MAX_LOG_ENTRIES})"),
            });
        }
        logs
    }

    fn set_host(&mut self, host: Box<dyn HostApi>) {
        self.store.data_mut().api = host;
    }

    fn fuel_spent(&self) -> u64 {
        self.spent
            + self
                .fuel
                .saturating_sub(self.store.get_fuel().unwrap_or(self.fuel))
    }
}
