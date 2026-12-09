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
    /// Finns den valfria exporten `ymer_spawned` (E-8)?
    fn has_spawned(&self) -> bool;
    /// Anropar `ymer_spawned(token, entity)`. Får bara anropas när `has_spawned` är sant.
    fn spawned(&mut self, token: u32, entity: u32) -> Result<()>;
    fn write_memory(&mut self, ptr: u32, data: &[u8]) -> Result<()>;
    fn read_memory(&mut self, ptr: u32, len: u32) -> Result<Vec<u8>>;
    fn take_logs(&mut self) -> Vec<LogMessage>;
    fn set_host(&mut self, host: Box<dyn HostApi>);
}

struct Host {
    logs: Vec<LogMessage>,
    /// Loggmeddelanden som kastades eftersom `logs` var full.
    logs_dropped: u64,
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
    /// Valfri (E-8): `ymer_spawned(token, entity)`.
    f_spawned: Option<TypedFunc<(u32, u32), ()>>,
}

const MAX_LOG_BYTES: usize = 8192;
/// Högsta antal väntande loggmeddelanden; resten räknas men sparas inte.
const MAX_LOG_ENTRIES: usize = 1000;
/// Samma gränser som `ymer_runtime::storage` (se `docs/abi.md`); kontrolleras här före kopiering.
const MAX_KEY_BYTES: u32 = 128;
const MAX_VALUE_BYTES: u32 = 1024 * 1024;
/// Bytes per bränsleenhet när värden kopierar ur eller in i modulens minne.
const BYTES_PER_FUEL: u64 = 1;

/// Drar bränsle för `bytes` kopierade bytes; slut bränsle ger samma trap som annars.
fn charge_copy(c: &mut Caller<'_, Host>, bytes: usize) -> wasmtime::Result<()> {
    let cost = (bytes as u64).div_ceil(BYTES_PER_FUEL);
    let left = c.get_fuel()?;
    if left < cost {
        c.set_fuel(0)?;
        return Err(wasmtime::Trap::OutOfFuel.into());
    }
    c.set_fuel(left - cost)
}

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
                |mut caller: Caller<'_, Host>,
                 level: u32,
                 ptr: u32,
                 len: u32|
                 -> wasmtime::Result<()> {
                    if caller.data().logs.len() >= MAX_LOG_ENTRIES {
                        caller.data_mut().logs_dropped += 1;
                        return Ok(());
                    }
                    charge_copy(&mut caller, (len as usize).min(MAX_LOG_BYTES))?;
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
                    Ok(())
                },
            )
            .map_err(|e| wt(e, "linker"))?;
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
        let f_spawned = if instance.get_export(&mut store, "ymer_spawned").is_some() {
            Some(export(&instance, &mut store, "ymer_spawned")?)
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
            f_spawned,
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
        linker.func_wrap(
            "ymer",
            "key_down",
            |c: Caller<'_, Host>, code: u32| -> u32 { u32::from(c.data().api.key_down(code)) },
        )?;
        linker.func_wrap(
            "ymer",
            "key_pressed",
            |c: Caller<'_, Host>, code: u32| -> u32 { u32::from(c.data().api.key_pressed(code)) },
        )?;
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
                    return Err(wasmtime::Error::msg(
                        "mouse_position: modulen saknar memory",
                    ));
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
        link_pointer(linker)?;
        link_storage(linker)?;
        link_assets(linker)?;
        link_textures(linker)?;
        link_launch(linker)?;
        link_scenes(linker)?;
        link_net(linker)?;
        link_http(linker)?;
        link_mods(linker)?;
        link_collision(linker)?;
        Ok(())
    })();
    r.map_err(|e| wt(e, "linker"))
}

/// Skriver `bytes` till modulens minne vid `out`. En pekare utanför minnet ger en trap.
fn put_guest(c: &mut Caller<'_, Host>, out: u32, bytes: &[u8], what: &str) -> wasmtime::Result<()> {
    let Some(Extern::Memory(m)) = c.get_export("memory") else {
        return Err(wasmtime::Error::msg(format!(
            "{what}: modulen saknar memory"
        )));
    };
    let start = out as usize;
    match m
        .data_mut(&mut *c)
        .get_mut(start..start.saturating_add(bytes.len()))
    {
        Some(dst) => {
            dst.copy_from_slice(bytes);
            Ok(())
        }
        None => Err(wasmtime::Error::msg(format!(
            "{what}: pekaren {out} ligger utanför modulens minne"
        ))),
    }
}

fn f32s_le(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// ABI-tillägg E-14 (`mouse_pressed`, `mouse_wheel`, `ui_has_pointer`, `screen_to_world`) och
/// E-13 (`text_input`).
fn link_pointer(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    linker.func_wrap(
        "ymer",
        "mouse_pressed",
        |c: Caller<'_, Host>, b: u32| -> u32 { u32::from(c.data().api.mouse_pressed(b)) },
    )?;
    linker.func_wrap(
        "ymer",
        "mouse_wheel",
        |mut c: Caller<'_, Host>, out: u32| -> wasmtime::Result<()> {
            let wheel = c.data().api.mouse_wheel();
            put_guest(&mut c, out, &f32s_le(&wheel), "mouse_wheel")
        },
    )?;
    linker.func_wrap(
        "ymer",
        "text_input",
        |mut c: Caller<'_, Host>, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let text = c.data().api.text_input();
            write_out(&mut c, text.as_bytes(), out, cap, "text_input")
        },
    )?;
    linker.func_wrap("ymer", "ui_has_pointer", |c: Caller<'_, Host>| -> u32 {
        u32::from(c.data().api.ui_has_pointer())
    })?;
    linker.func_wrap(
        "ymer",
        "screen_to_world",
        |mut c: Caller<'_, Host>, x: f32, y: f32, out: u32| -> wasmtime::Result<u32> {
            let Some(point) = c.data().api.screen_to_world(x, y) else {
                return Ok(0);
            };
            put_guest(&mut c, out, &f32s_le(&point), "screen_to_world")?;
            Ok(1)
        },
    )?;
    Ok(())
}

/// Kopierar `len` bytes från modulens minne. En pekare utanför minnet ger en trap.
fn guest_bytes(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    what: &str,
) -> wasmtime::Result<Vec<u8>> {
    let Some(Extern::Memory(m)) = c.get_export("memory") else {
        return Err(wasmtime::Error::msg(format!(
            "{what}: modulen saknar memory"
        )));
    };
    let start = ptr as usize;
    let range = start..start.saturating_add(len as usize);
    let Some(src) = m.data(&*c).get(range) else {
        return Err(wasmtime::Error::msg(format!(
            "{what}: pekaren {ptr} (längd {len}) ligger utanför modulens minne"
        )));
    };
    let bytes = src.to_vec();
    charge_copy(c, bytes.len())?;
    Ok(bytes)
}

/// Nyckeln som text, eller `None` om den inte är UTF-8 (ogiltig nyckel, inte en trap).
fn guest_key(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    what: &str,
) -> wasmtime::Result<Option<String>> {
    // Längden kontrolleras före kopieringen; en för lång nyckel är en ogiltig nyckel.
    if len > MAX_KEY_BYTES {
        return Ok(None);
    }
    Ok(String::from_utf8(guest_bytes(c, ptr, len, what)?).ok())
}

/// ABI-tillägg: `storage_read`, `storage_write`, `storage_remove` (se `docs/abi.md`).
fn link_storage(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    use crate::host::StorageFault;
    const MISSING: i32 = -1;
    const TOO_SMALL: i32 = -2;
    linker.func_wrap(
        "ymer",
        "storage_read",
        |mut c: Caller<'_, Host>, kp: u32, kl: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let Some(key) = guest_key(&mut c, kp, kl, "storage_read")? else {
                return Ok(StorageFault::InvalidKey.code());
            };
            let value = match c.data().api.storage_read(&key) {
                Ok(Some(v)) => v,
                Ok(None) => return Ok(MISSING),
                Err(fault) => return Ok(fault.code()),
            };
            let Ok(len) = i32::try_from(value.len()) else {
                return Ok(StorageFault::ValueTooLarge.code());
            };
            // Med `cap == 0` är anropet en storleksfråga: inget skrivs.
            if cap == 0 {
                return Ok(len);
            }
            if value.len() > cap as usize {
                return Ok(TOO_SMALL);
            }
            let Some(Extern::Memory(m)) = c.get_export("memory") else {
                return Err(wasmtime::Error::msg("storage_read: modulen saknar memory"));
            };
            charge_copy(&mut c, value.len())?;
            let start = out as usize;
            match m
                .data_mut(&mut c)
                .get_mut(start..start.saturating_add(value.len()))
            {
                Some(dst) => {
                    dst.copy_from_slice(&value);
                    Ok(len)
                }
                None => Err(wasmtime::Error::msg(format!(
                    "storage_read: pekaren {out} ligger utanför modulens minne"
                ))),
            }
        },
    )?;
    linker.func_wrap(
        "ymer",
        "storage_write",
        |mut c: Caller<'_, Host>, kp: u32, kl: u32, vp: u32, vl: u32| -> wasmtime::Result<i32> {
            let Some(key) = guest_key(&mut c, kp, kl, "storage_write")? else {
                return Ok(StorageFault::InvalidKey.code());
            };
            if vl > MAX_VALUE_BYTES {
                return Ok(StorageFault::ValueTooLarge.code());
            }
            let value = guest_bytes(&mut c, vp, vl, "storage_write")?;
            Ok(match c.data_mut().api.storage_write(&key, &value) {
                Ok(()) => 0,
                Err(fault) => fault.code(),
            })
        },
    )?;
    linker.func_wrap(
        "ymer",
        "storage_remove",
        |mut c: Caller<'_, Host>, kp: u32, kl: u32| -> wasmtime::Result<i32> {
            let Some(key) = guest_key(&mut c, kp, kl, "storage_remove")? else {
                return Ok(StorageFault::InvalidKey.code());
            };
            Ok(match c.data_mut().api.storage_remove(&key) {
                Ok(existed) => i32::from(existed),
                Err(fault) => fault.code(),
            })
        },
    )?;
    Ok(())
}

/// Största fil som `asset_read` lämnar ut (-4 över det).
const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;

/// Sökvägen från modulen, eller `None` om den bryter mot reglerna (-3, ingen trap).
fn guest_asset_path(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    prefix: bool,
    what: &str,
) -> wasmtime::Result<Option<String>> {
    // Längden kontrolleras före kopieringen.
    if len as usize > crate::host::MAX_ASSET_PATH_BYTES {
        return Ok(None);
    }
    let Ok(path) = String::from_utf8(guest_bytes(c, ptr, len, what)?) else {
        return Ok(None);
    };
    Ok(crate::host::valid_asset_path(&path, prefix).then_some(path))
}

/// Skriver `bytes` till `out` med samma konvention som `storage_read`: `cap == 0` är en
/// storleksfråga, för litet ger -2 och inget skrivs, annars antalet bytes.
fn write_out(
    c: &mut Caller<'_, Host>,
    bytes: &[u8],
    out: u32,
    cap: u32,
    what: &str,
) -> wasmtime::Result<i32> {
    const TOO_SMALL: i32 = -2;
    let Ok(len) = i32::try_from(bytes.len()) else {
        return Ok(-4);
    };
    if cap == 0 {
        return Ok(len);
    }
    if bytes.len() > cap as usize {
        return Ok(TOO_SMALL);
    }
    let Some(Extern::Memory(m)) = c.get_export("memory") else {
        return Err(wasmtime::Error::msg(format!(
            "{what}: modulen saknar memory"
        )));
    };
    charge_copy(c, bytes.len())?;
    let start = out as usize;
    match m
        .data_mut(&mut *c)
        .get_mut(start..start.saturating_add(bytes.len()))
    {
        Some(dst) => {
            dst.copy_from_slice(bytes);
            Ok(len)
        }
        None => Err(wasmtime::Error::msg(format!(
            "{what}: pekaren {out} ligger utanför modulens minne"
        ))),
    }
}

/// ABI-tillägg E-1: `texture_id` (se `docs/abi.md`). Ett ogiltigt namn ger 0, ingen trap.
fn link_textures(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    linker.func_wrap(
        "ymer",
        "texture_id",
        |mut c: Caller<'_, Host>, np: u32, nl: u32| -> wasmtime::Result<u32> {
            let Some(name) = guest_asset_path(&mut c, np, nl, false, "texture_id")? else {
                return Ok(0);
            };
            Ok(c.data_mut().api.texture_id(&name))
        },
    )?;
    Ok(())
}

/// Scensökvägen från modulen, eller `None` om den bryter mot reglerna (-3, ingen trap).
fn guest_scene_path(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    what: &str,
) -> wasmtime::Result<Option<crate::host::ScenePath>> {
    // Längden kontrolleras före kopieringen (`storage:` plus en nyckel ryms inom gränsen).
    if len as usize > crate::host::MAX_ASSET_PATH_BYTES {
        return Ok(None);
    }
    let Ok(path) = String::from_utf8(guest_bytes(c, ptr, len, what)?) else {
        return Ok(None);
    };
    Ok(crate::host::ScenePath::parse(&path))
}

/// ABI-tillägg E-10: `scene_load`, `scene_save`, `scene_spawn`, `scene_current`.
fn link_scenes(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const INVALID: i32 = -3;
    linker.func_wrap(
        "ymer",
        "scene_load",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32| -> wasmtime::Result<i32> {
            let Some(path) = guest_scene_path(&mut c, pp, pl, "scene_load")? else {
                return Ok(INVALID);
            };
            Ok(c.data_mut().api.scene_load(&path))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "scene_save",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32| -> wasmtime::Result<i32> {
            // Bara lagringen går att skriva till.
            let Some(path @ crate::host::ScenePath::Storage(_)) =
                guest_scene_path(&mut c, pp, pl, "scene_save")?
            else {
                return Ok(INVALID);
            };
            Ok(c.data_mut().api.scene_save(&path))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "scene_spawn",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32, parent: u32| -> wasmtime::Result<u32> {
            let Some(path) = guest_scene_path(&mut c, pp, pl, "scene_spawn")? else {
                return Ok(0);
            };
            Ok(c.data_mut().api.scene_spawn(&path, parent))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "scene_current",
        |mut c: Caller<'_, Host>, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let name = c.data().api.scene_current();
            write_out(&mut c, name.as_bytes(), out, cap, "scene_current")
        },
    )?;
    Ok(())
}

/// ABI-tillägg E-18: `launch_arg`, `unix_seconds`, `platform` (se `docs/abi.md`).
fn link_launch(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const MISSING: i32 = -1;
    const INVALID: i32 = -3;
    linker.func_wrap(
        "ymer",
        "launch_arg",
        |mut c: Caller<'_, Host>, kp: u32, kl: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            // Längden kontrolleras före kopieringen.
            if kl as usize > crate::host::MAX_LAUNCH_KEY_BYTES {
                return Ok(INVALID);
            }
            let bytes = guest_bytes(&mut c, kp, kl, "launch_arg")?;
            let Some(key) = String::from_utf8(bytes)
                .ok()
                .filter(|k| crate::host::valid_launch_key(k))
            else {
                return Ok(INVALID);
            };
            let Some(value) = c.data().api.launch_arg(&key) else {
                return Ok(MISSING);
            };
            write_out(&mut c, value.as_bytes(), out, cap, "launch_arg")
        },
    )?;
    linker.func_wrap("ymer", "unix_seconds", |c: Caller<'_, Host>| -> u64 {
        c.data().api.unix_seconds()
    })?;
    linker.func_wrap("ymer", "platform", |c: Caller<'_, Host>| -> u32 {
        c.data().api.platform()
    })?;
    Ok(())
}

/// Text från modulen som är högst `max` bytes, eller `None` om den är längre (kontrolleras
/// före kopieringen) eller inte UTF-8.
fn guest_text(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    max: usize,
    what: &str,
) -> wasmtime::Result<Option<String>> {
    if len as usize > max {
        return Ok(None);
    }
    Ok(String::from_utf8(guest_bytes(c, ptr, len, what)?).ok())
}

/// En adress från modulen som går att använda (se [`crate::host::url_scheme`]).
fn guest_url(
    c: &mut Caller<'_, Host>,
    ptr: u32,
    len: u32,
    what: &str,
) -> wasmtime::Result<Option<String>> {
    let url = guest_text(c, ptr, len, crate::host::MAX_URL_BYTES, what)?;
    Ok(url.filter(|u| crate::host::url_scheme(u).is_some()))
}

/// Svaret på `net_recv`/`http_poll`: `peek` ger storleken, `take` innehållet. Samma konvention
/// som `storage_read` (`cap == 0` är en storleksfråga, -2 för litet och inget tas).
fn deliver(
    c: &mut Caller<'_, Host>,
    peeked: Result<Option<usize>, i32>,
    take: impl FnOnce(&mut Host) -> Option<Vec<u8>>,
    out: u32,
    cap: u32,
    what: &str,
) -> wasmtime::Result<i32> {
    const NOTHING: i32 = -1;
    const TOO_SMALL: i32 = -2;
    let len = match peeked {
        Err(code) => return Ok(code),
        Ok(None) => return Ok(NOTHING),
        Ok(Some(len)) => len,
    };
    if cap == 0 {
        return Ok(i32::try_from(len).unwrap_or(i32::MAX));
    }
    if len > cap as usize {
        return Ok(TOO_SMALL);
    }
    // Kontrollera att utrymmet finns innan något tas ur kön.
    let in_memory = match c.get_export("memory") {
        Some(Extern::Memory(m)) => (out as usize)
            .checked_add(len)
            .is_some_and(|end| end <= m.data_size(&*c)),
        _ => false,
    };
    if !in_memory {
        return Err(wasmtime::Error::msg(format!(
            "{what}: pekaren {out} (längd {len}) ligger utanför modulens minne"
        )));
    }
    let bytes = take(c.data_mut()).unwrap_or_default();
    write_out(c, &bytes, out, cap, what)
}

/// ABI-tillägg E-11: `net_connect`, `net_state`, `net_send`, `net_recv`, `net_close`.
fn link_net(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const TOO_LARGE: i32 = -4;
    linker.func_wrap(
        "ymer",
        "net_connect",
        |mut c: Caller<'_, Host>, up: u32, ul: u32| -> wasmtime::Result<u32> {
            let Some(url) = guest_url(&mut c, up, ul, "net_connect")? else {
                return Ok(0);
            };
            Ok(c.data_mut().api.net_connect(&url))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "net_state",
        |mut c: Caller<'_, Host>, h: u32| -> u32 { c.data_mut().api.net_state(h) },
    )?;
    linker.func_wrap(
        "ymer",
        "net_send",
        |mut c: Caller<'_, Host>, h: u32, p: u32, l: u32| -> wasmtime::Result<i32> {
            if l as usize > crate::host::MAX_NET_FRAME_BYTES {
                return Ok(TOO_LARGE);
            }
            let frame = guest_bytes(&mut c, p, l, "net_send")?;
            Ok(c.data_mut().api.net_send(h, &frame))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "net_recv",
        |mut c: Caller<'_, Host>, h: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let peeked = c.data_mut().api.net_peek(h);
            deliver(
                &mut c,
                peeked,
                |host| host.api.net_pop(h),
                out,
                cap,
                "net_recv",
            )
        },
    )?;
    linker.func_wrap("ymer", "net_close", |mut c: Caller<'_, Host>, h: u32| {
        c.data_mut().api.net_close(h)
    })?;
    Ok(())
}

/// Huvudena som JSON-objekt med strängvärden (tomt = inga), sorterade efter namn; `None` om
/// JSON:en är fel, ett namn inte är en token eller ett värde har styrtecken (utom tab).
fn parse_headers(json: &str) -> Option<Vec<(String, String)>> {
    if json.is_empty() {
        return Some(Vec::new());
    }
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json).ok()?;
    let mut headers = Vec::new();
    for (name, value) in map {
        let value = value.as_str()?.to_string();
        let token = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token || value.chars().any(|c| c.is_control() && c != '\t') {
            return None;
        }
        headers.push((name, value));
    }
    headers.sort();
    Some(headers)
}

/// ABI-tillägg E-12: `http_start`, `http_poll`, `http_cancel`.
fn link_http(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    use crate::host::{MAX_HTTP_BODY_BYTES, MAX_HTTP_HEADERS_BYTES, MAX_HTTP_METHOD_BYTES};
    linker.func_wrap(
        "ymer",
        "http_start",
        |mut c: Caller<'_, Host>,
         mp: u32,
         ml: u32,
         up: u32,
         ul: u32,
         hp: u32,
         hl: u32,
         bp: u32,
         bl: u32|
         -> wasmtime::Result<u32> {
            // Alla längder kontrolleras före någon kopiering.
            if ml as usize > MAX_HTTP_METHOD_BYTES
                || ul as usize > crate::host::MAX_URL_BYTES
                || hl as usize > MAX_HTTP_HEADERS_BYTES
                || bl as usize > MAX_HTTP_BODY_BYTES
            {
                return Ok(0);
            }
            let method = guest_text(&mut c, mp, ml, MAX_HTTP_METHOD_BYTES, "http_start")?
                .filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_uppercase()));
            let url = guest_url(&mut c, up, ul, "http_start")?;
            let headers = guest_text(&mut c, hp, hl, MAX_HTTP_HEADERS_BYTES, "http_start")?;
            let body = guest_bytes(&mut c, bp, bl, "http_start")?;
            let (Some(method), Some(url), Some(headers)) =
                (method, url, headers.as_deref().and_then(parse_headers))
            else {
                return Ok(0);
            };
            Ok(c.data_mut().api.http_start(crate::host::HttpCall {
                method,
                url,
                headers,
                body,
            }))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "http_poll",
        |mut c: Caller<'_, Host>, id: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let peeked = c.data_mut().api.http_peek(id);
            deliver(
                &mut c,
                peeked,
                |host| host.api.http_take(id),
                out,
                cap,
                "http_poll",
            )
        },
    )?;
    linker.func_wrap("ymer", "http_cancel", |mut c: Caller<'_, Host>, id: u32| {
        c.data_mut().api.http_cancel(id)
    })?;
    Ok(())
}

/// ABI-tillägg E-15: `overlap_aabb`, `raycast`, `move_aabb` (se `docs/abi.md`, "Collision").
/// Ogiltiga argument (inte ändliga, negativ halv storlek, nollriktning) når aldrig värden.
fn link_collision(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const INVALID: i32 = -3;
    fn finite(v: &[f32]) -> bool {
        v.iter().all(|x| x.is_finite())
    }
    /// Varje fråga kostar bränsle per kolliderare den går igenom.
    fn charge_query(c: &mut Caller<'_, Host>) -> wasmtime::Result<()> {
        let n = c.data().api.collider_count();
        charge_copy(c, n)
    }
    linker.func_wrap(
        "ymer",
        "overlap_aabb",
        |mut c: Caller<'_, Host>,
         x: f32,
         y: f32,
         hx: f32,
         hy: f32,
         out: u32,
         cap: u32|
         -> wasmtime::Result<i32> {
            if !finite(&[x, y, hx, hy]) || hx < 0.0 || hy < 0.0 {
                return Ok(INVALID);
            }
            charge_query(&mut c)?;
            let ids = c.data().api.overlap_aabb([x, y], [hx, hy]);
            let fit = ids.len().min(cap as usize / 4);
            if fit > 0 {
                let bytes: Vec<u8> = ids[..fit].iter().flat_map(|id| id.to_le_bytes()).collect();
                charge_copy(&mut c, bytes.len())?;
                put_guest(&mut c, out, &bytes, "overlap_aabb")?;
            }
            Ok(i32::try_from(ids.len()).unwrap_or(i32::MAX))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "raycast",
        |mut c: Caller<'_, Host>,
         ox: f32,
         oy: f32,
         dx: f32,
         dy: f32,
         max: f32,
         out: u32|
         -> wasmtime::Result<u32> {
            let len = (dx * dx + dy * dy).sqrt();
            if !finite(&[ox, oy, dx, dy, max]) || max < 0.0 || len <= 0.0 || !len.is_finite() {
                return Ok(0);
            }
            charge_query(&mut c)?;
            let Some(hit) = c.data().api.raycast([ox, oy], [dx / len, dy / len], max) else {
                return Ok(0);
            };
            let mut bytes = hit.entity.to_le_bytes().to_vec();
            bytes.extend(f32s_le(&[
                hit.distance,
                hit.point[0],
                hit.point[1],
                hit.normal[0],
                hit.normal[1],
            ]));
            put_guest(&mut c, out, &bytes, "raycast")?;
            Ok(hit.entity)
        },
    )?;
    linker.func_wrap(
        "ymer",
        "move_aabb",
        |mut c: Caller<'_, Host>,
         x: f32,
         y: f32,
         hx: f32,
         hy: f32,
         dx: f32,
         dy: f32,
         out: u32|
         -> wasmtime::Result<i32> {
            if !finite(&[x, y, hx, hy, dx, dy]) || hx < 0.0 || hy < 0.0 {
                return Ok(INVALID);
            }
            charge_query(&mut c)?;
            let (pos, contacts) = c.data().api.move_aabb([x, y], [hx, hy], [dx, dy]);
            put_guest(&mut c, out, &f32s_le(&pos), "move_aabb")?;
            Ok(contacts as i32)
        },
    )?;
    Ok(())
}

/// ABI-tillägg E-17: `mods_list`, `mods_digest`, `mods_set_enabled` (se `docs/abi.md`, "Mods").
fn link_mods(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const INVALID: i32 = -3;
    linker.func_wrap(
        "ymer",
        "mods_list",
        |mut c: Caller<'_, Host>, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let json = c.data().api.mods_list();
            write_out(&mut c, json.as_bytes(), out, cap, "mods_list")
        },
    )?;
    linker.func_wrap(
        "ymer",
        "mods_digest",
        |mut c: Caller<'_, Host>, out: u32| -> wasmtime::Result<u32> {
            let (count, digest) = c.data().api.mods_digest();
            put_guest(&mut c, out, &digest, "mods_digest")?;
            Ok(count)
        },
    )?;
    linker.func_wrap(
        "ymer",
        "mods_set_enabled",
        |mut c: Caller<'_, Host>, ip: u32, il: u32, on: u32| -> wasmtime::Result<i32> {
            let Some(id) = guest_text(
                &mut c,
                ip,
                il,
                crate::host::MAX_MOD_ID_BYTES,
                "mods_set_enabled",
            )?
            .filter(|id| crate::host::valid_mod_id(id)) else {
                return Ok(INVALID);
            };
            Ok(c.data_mut().api.mods_set_enabled(&id, on != 0))
        },
    )?;
    Ok(())
}

/// ABI-tillägg E-2: `asset_read`, `asset_exists`, `asset_list` (se `docs/abi.md`).
fn link_assets(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const MISSING: i32 = -1;
    const INVALID: i32 = -3;
    const TOO_LARGE: i32 = -4;
    linker.func_wrap(
        "ymer",
        "asset_read",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let Some(path) = guest_asset_path(&mut c, pp, pl, false, "asset_read")? else {
                return Ok(INVALID);
            };
            let Some(bytes) = c.data().api.asset_read(&path) else {
                return Ok(MISSING);
            };
            if bytes.len() > MAX_ASSET_BYTES {
                return Ok(TOO_LARGE);
            }
            write_out(&mut c, &bytes, out, cap, "asset_read")
        },
    )?;
    linker.func_wrap(
        "ymer",
        "asset_exists",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32| -> wasmtime::Result<i32> {
            let Some(path) = guest_asset_path(&mut c, pp, pl, false, "asset_exists")? else {
                return Ok(INVALID);
            };
            Ok(i32::from(c.data().api.asset_exists(&path)))
        },
    )?;
    linker.func_wrap(
        "ymer",
        "asset_list",
        |mut c: Caller<'_, Host>, pp: u32, pl: u32, out: u32, cap: u32| -> wasmtime::Result<i32> {
            let Some(prefix) = guest_asset_path(&mut c, pp, pl, true, "asset_list")? else {
                return Ok(INVALID);
            };
            let mut names = c.data().api.asset_list(&prefix);
            names.retain(|n| n.starts_with(&prefix));
            names.sort();
            names.dedup();
            let mut blob = Vec::new();
            for name in names {
                blob.extend_from_slice(name.as_bytes());
                blob.push(0);
            }
            write_out(&mut c, &blob, out, cap, "asset_list")
        },
    )?;
    Ok(())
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
}
