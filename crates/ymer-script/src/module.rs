//! `GameModule`: laddar en spelmodul och kör dess system enligt ABI v1.

use anyhow::{Context, Result, bail, ensure};

use crate::description::Description;
use crate::engine::Guest;
use crate::host::HostApi;
use crate::trace::{RecordingHost, SharedTrace};

/// Gränser per anrop in i modulen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Wasm-bränsle (ungefär instruktioner) per anrop. Slut bränsle ger fel.
    pub fuel: u64,
    /// Högsta linjära minne i byte.
    pub max_memory_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            fuel: 1_000_000_000,
            max_memory_bytes: 256 * 1024 * 1024,
        }
    }
}

/// Vilken wasm-motor som kör modulen. Modul-ABI:t och beteendet är detsamma (se `docs/abi.md`,
/// "Engines"); det som skiljer är hastighet, starttid och bränslets exakta mått.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmEngine {
    /// wasmtime med Cranelift (JIT). Native skrivbord.
    Wasmtime,
    /// wasmi, hela modulen översätts vid laddning (långsam start, jämn körning).
    Wasmi,
    /// wasmi, varje funktion översätts första gången den anropas (snabb start; de första
    /// anropen betalar översättningen).
    WasmiLazy,
}

impl WasmEngine {
    /// Är motorn inbyggd i det här bygget (cargo-funktionerna `wasmtime`, `wasmi`)?
    pub fn available(self) -> bool {
        match self {
            WasmEngine::Wasmtime => cfg!(feature = "wasmtime"),
            WasmEngine::Wasmi | WasmEngine::WasmiLazy => cfg!(feature = "wasmi"),
        }
    }
}

impl WasmEngine {
    /// Motorn som miljövariabeln `YMER_WASM_ENGINE` (`wasmtime`, `wasmi`, `wasmi-lazy`) väljer,
    /// om den är satt till en inbyggd motor.
    pub fn from_env() -> Option<WasmEngine> {
        let engine = match std::env::var("YMER_WASM_ENGINE").ok()?.as_str() {
            "wasmtime" => WasmEngine::Wasmtime,
            "wasmi" => WasmEngine::Wasmi,
            "wasmi-lazy" => WasmEngine::WasmiLazy,
            _ => return None,
        };
        engine.available().then_some(engine)
    }
}

impl Default for WasmEngine {
    /// `YMER_WASM_ENGINE` om den är satt (för att köra en hel testsvit med en annan motor),
    /// annars wasmtime om den finns, annars wasmi med lat översättning.
    fn default() -> Self {
        if let Some(engine) = WasmEngine::from_env() {
            return engine;
        }
        if cfg!(feature = "wasmtime") {
            WasmEngine::Wasmtime
        } else {
            WasmEngine::WasmiLazy
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMessage {
    /// 0 error, 1 warn, 2 info, 3 debug.
    pub level: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Despawn {
        entity: u32,
    },
    /// `(komponentindex, komponentbytes)`. `token` är satt för kind 3 (E-8): runtimen
    /// rapporterar entitetens id med `ymer_spawned(token, entity)`.
    Spawn {
        token: Option<u32>,
        components: Vec<(u32, Vec<u8>)>,
    },
}

/// Det modulen får veta inför `ymer_ui`: vyns storlek (logiska punkter), skala och
/// id:n på de noder som klickades sedan förra framen.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct UiInput<'a> {
    pub viewport: [f32; 2],
    pub scale: f32,
    pub clicked: &'a [String],
    /// E-13: textfält vars värde ändrades sedan förra bildrutan: `(id, nytt värde)`.
    pub changed: &'a [(String, String)],
}

/// Kodar [`UiInput`] som UI-indata-blobben: `f32 width, f32 height, f32 scale,
/// u32 click_count`, sedan per klick `u32 len` och UTF-8-bytes, sist (E-13) `u32 change_count`
/// och per ändring id och värde som `u32 len` plus UTF-8-bytes. Little-endian.
pub fn encode_ui_input(input: &UiInput) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [input.viewport[0], input.viewport[1], input.scale] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(input.clicked.len() as u32).to_le_bytes());
    for id in input.clicked {
        out.extend_from_slice(&(id.len() as u32).to_le_bytes());
        out.extend_from_slice(id.as_bytes());
    }
    out.extend_from_slice(&(input.changed.len() as u32).to_le_bytes());
    for (id, value) in input.changed {
        for s in [id, value] {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemOutput {
    /// Samma storlek och ordning som indata-rows-blobben.
    pub rows: Vec<u8>,
    pub commands: Vec<Command>,
}

pub struct GameModule {
    guest: Box<dyn Guest>,
    /// Delad, så att runtimen kan hålla den under ett anrop utan att klona hela beskrivningen.
    description: std::sync::Arc<Description>,
    /// Pågående inspelning (se [`crate::trace`]).
    trace: Option<SharedTrace>,
    /// Runtimens block i modulens minne för indata, `(ptr, storlek)`: återanvänds mellan anropen
    /// (P5b), så att varje anrop slipper ett `alloc` och ett `dealloc`.
    input: (u32, u32),
    /// Tid i modulens anrop (inklusive värdfunktionerna de anropar) sedan laddningen.
    busy: std::time::Duration,
}

impl GameModule {
    /// Laddar med standardgränser.
    pub fn load(wasm: &[u8]) -> Result<GameModule> {
        Self::load_with_limits(wasm, Limits::default())
    }

    pub fn load_with_limits(wasm: &[u8], limits: Limits) -> Result<GameModule> {
        Self::load_with_engine(wasm, limits, WasmEngine::default())
    }

    /// Laddar med en vald wasm-motor. Fel om motorn inte är inbyggd i det här bygget.
    pub fn load_with_engine(wasm: &[u8], limits: Limits, engine: WasmEngine) -> Result<GameModule> {
        let guest: Box<dyn Guest> = match engine {
            #[cfg(feature = "wasmtime")]
            WasmEngine::Wasmtime => Box::new(crate::engine::WasmtimeGuest::new(wasm, &limits)?),
            #[cfg(feature = "wasmi")]
            WasmEngine::Wasmi => Box::new(crate::engine::WasmiGuest::new(wasm, &limits, false)?),
            #[cfg(feature = "wasmi")]
            WasmEngine::WasmiLazy => Box::new(crate::engine::WasmiGuest::new(wasm, &limits, true)?),
            #[allow(unreachable_patterns)]
            other => bail!("wasm-motorn {other:?} är inte inbyggd i det här bygget"),
        };
        Self::from_guest(guest)
    }

    fn from_guest(mut guest: Box<dyn Guest>) -> Result<GameModule> {
        let version = guest.abi_version()?;
        ensure!(
            version == 1,
            "modulen har ABI-version {version}, runtimen stöder bara version 1"
        );
        let packed = guest.describe()?;
        let json = read_packed(guest.as_mut(), packed)?;
        let description = std::sync::Arc::new(Description::from_json(&json)?);
        Ok(GameModule {
            guest,
            description,
            trace: None,
            input: (0, 0),
            busy: std::time::Duration::ZERO,
        })
    }

    pub fn description(&self) -> &Description {
        &self.description
    }

    /// Beskrivningen som delad referens (billig att klona).
    pub fn description_arc(&self) -> std::sync::Arc<Description> {
        std::sync::Arc::clone(&self.description)
    }

    /// Byter ut det värden modulen når via importerna `time_seconds`, `random_u32`,
    /// `key_down` med flera. Utan anrop får modulen neutrala värden (noll, falskt).
    /// Värden ägs av modulen (wasm-motorns lagring kräver `'static`); den som kör
    /// ett spel sätter en ny ögonblicksbild före varje bildruta.
    pub fn set_host(&mut self, host: Box<dyn HostApi>) {
        let host: Box<dyn HostApi> = match &self.trace {
            Some(trace) => Box::new(RecordingHost {
                inner: host,
                trace: trace.clone(),
            }),
            None => host,
        };
        self.guest.set_host(host);
    }

    /// Börjar spela in modulens anrop och värdens svar (se [`crate::trace`]). Ska anropas innan
    /// något system körts, och före nästa [`GameModule::set_host`]; inspelningen kan sedan
    /// spelas upp mot en nyss laddad modul med [`crate::trace::replay`].
    pub fn start_trace(&mut self) {
        self.trace = Some(crate::trace::new_trace());
    }

    /// Markerar början på en bildruta i inspelningen (`entities`: världens storlek).
    pub fn trace_frame(&mut self, frame: u32, entities: u32) {
        if let Some(t) = &self.trace {
            t.lock()
                .unwrap_or_else(|p| p.into_inner())
                .frame(frame, entities);
        }
    }

    /// Avslutar inspelningen och ger den som bytes (`None` om ingen pågick).
    pub fn finish_trace(&mut self) -> Option<Vec<u8>> {
        self.trace.take().map(crate::trace::finish)
    }

    fn record(&self, f: impl FnOnce(&mut crate::trace::TraceWriter)) {
        if let Some(t) = &self.trace {
            f(&mut t.lock().unwrap_or_else(|p| p.into_inner()));
        }
    }

    /// Bränsle som modulen förbrukat sedan den laddades: ungefär antal wasm-instruktioner. Mäts
    /// av motorn; wasmtime och wasmi räknar inte exakt lika.
    pub fn fuel_spent(&self) -> u64 {
        self.guest.fuel_spent()
    }

    /// Tid i modulens anrop (system, UI, `ymer_spawned`, med värdfunktionerna de anropar) sedan
    /// laddningen. Resten av en bildruta är motorns (ECS, rader, kommandon, rendering).
    pub fn module_time(&self) -> std::time::Duration {
        self.busy
    }

    /// Hämtar och tömmer loggmeddelanden som modulen skickat via `ymer.log`.
    pub fn take_logs(&mut self) -> Vec<LogMessage> {
        self.guest.take_logs()
    }

    /// Har modulen den valfria exporten `ymer_spawned` (E-8)?
    pub fn has_spawned_callback(&self) -> bool {
        self.guest.has_spawned()
    }

    /// Talar om för modulen att spawn-kommandot med `token` gav entiteten `entity`
    /// (`ymer_spawned`). Utan exporten händer ingenting.
    pub fn notify_spawned(&mut self, token: u32, entity: u32) -> Result<()> {
        if !self.guest.has_spawned() {
            return Ok(());
        }
        self.record(|t| t.spawned(token, entity));
        let start = std::time::Instant::now();
        let result = self.guest.spawned(token, entity);
        self.busy += start.elapsed();
        self.record(|t| t.result(result.as_ref().ok().map(|()| &[][..])));
        result
    }

    /// Har modulen exporten `ymer_ui`? (Se `docs/abi.md`.)
    pub fn has_ui(&self) -> bool {
        self.guest.has_ui()
    }

    /// Anropar `ymer_ui` en gång med indata-blobben (se [`encode_ui_input`]) och ger
    /// modulens UI-träd som rå JSON. `None` om modulen saknar exporten; en tom vektor
    /// betyder att modulen inte visar något den här framen.
    pub fn run_ui(&mut self, dt: f32, input: &[u8]) -> Result<Option<Vec<u8>>> {
        if !self.guest.has_ui() {
            return Ok(None);
        }
        self.record(|t| t.ui(dt, input));
        let start = std::time::Instant::now();
        let result = self.run_ui_inner(dt, input);
        self.busy += start.elapsed();
        self.record(|t| t.result(result.as_ref().ok().map(Vec::as_slice)));
        result.map(Some)
    }

    /// Skriver `bytes` i indatablocket (ett större vid behov) och ger pekaren och längden.
    fn write_input(&mut self, bytes: &[u8]) -> Result<(u32, u32)> {
        let len = u32::try_from(bytes.len()).context("indatat är för stort")?;
        if len > self.input.1 || self.input.0 == 0 {
            let (ptr, size) = std::mem::take(&mut self.input);
            if ptr != 0 {
                self.guest.dealloc(ptr, size)?;
            }
            // Lite att växa i, utan att en jättestor blob dubblar minnet.
            let size = len.max(256).saturating_add(len.min(64 * 1024) / 2);
            self.input = (self.guest.alloc(size)?, size);
        }
        self.guest.write_memory(self.input.0, bytes)?;
        Ok((self.input.0, len))
    }

    fn run_ui_inner(&mut self, dt: f32, input: &[u8]) -> Result<Vec<u8>> {
        let (ptr, in_len) = self.write_input(input)?;
        let packed = self.guest.run_ui(dt, ptr, in_len)?;
        let (optr, olen) = unpack(packed);
        if olen == 0 {
            return Ok(Vec::new());
        }
        let blob = self.guest.read_memory(optr, olen)?;
        self.guest.dealloc(optr, olen)?;
        Ok(blob)
    }

    /// Kör system `id` med en rows-blob (se [`crate::rows`]).
    pub fn run_system(&mut self, id: u32, dt: f32, rows: &[u8]) -> Result<SystemOutput> {
        let blob = self.run_system_raw(id, dt, rows)?;
        parse_output(&self.description, blob, rows.len())
    }

    /// Som [`GameModule::run_system`], men ger utdata-blobben otolkad.
    pub(crate) fn run_system_raw(&mut self, id: u32, dt: f32, rows: &[u8]) -> Result<Vec<u8>> {
        self.record(|t| t.system(id, dt, rows));
        let start = std::time::Instant::now();
        let result = self.run_system_inner(id, dt, rows);
        self.busy += start.elapsed();
        self.record(|t| t.result(result.as_ref().ok().map(Vec::as_slice)));
        result
    }

    fn run_system_inner(&mut self, id: u32, dt: f32, rows: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            self.description.system(id).is_some(),
            "modulen har inget system med id {id}"
        );
        let (ptr, in_len) = self.write_input(rows)?;
        let packed = self.guest.run_system(id, dt, ptr, in_len)?;
        // 0 är gästens svar på ett fel (den loggar orsaken); ingen bloc att läsa eller frigöra.
        if packed == 0 {
            let name = self.description.system(id).map_or("", |s| &s.name);
            bail!(
                "system {id} ({name:?}) failed inside the module (the reason is in the module's log)"
            );
        }
        let (optr, olen) = unpack(packed);
        let blob = self.guest.read_memory(optr, olen)?;
        self.guest.dealloc(optr, olen)?;
        Ok(blob)
    }
}

fn unpack(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, packed as u32)
}

fn read_packed(guest: &mut dyn Guest, packed: u64) -> Result<Vec<u8>> {
    let (ptr, len) = unpack(packed);
    let bytes = guest.read_memory(ptr, len)?;
    guest.dealloc(ptr, len)?;
    Ok(bytes)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            bail!("output-blobben är för kort");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

fn parse_output(desc: &Description, mut blob: Vec<u8>, rows_len: usize) -> Result<SystemOutput> {
    let mut r = Reader(&blob);
    r.take(rows_len)
        .context("output-blobben är kortare än rows-delen")?;
    let count = r.u32().context("output-blobben saknar command_count")?;
    let mut commands = Vec::new();
    for i in 0..count {
        let kind = r.u32().with_context(|| format!("kommando {i}"))?;
        match kind {
            1 => commands.push(Command::Despawn {
                entity: r.u32().with_context(|| format!("despawn-kommando {i}"))?,
            }),
            2 | 3 => {
                let token = if kind == 3 {
                    Some(
                        r.u32()
                            .with_context(|| format!("spawn-kommando {i} (token)"))?,
                    )
                } else {
                    None
                };
                let n = r.u32().with_context(|| format!("spawn-kommando {i}"))?;
                let mut components = Vec::new();
                for _ in 0..n {
                    let idx = r.u32().with_context(|| format!("spawn-kommando {i}"))?;
                    let comp = desc.component(idx as usize).with_context(|| {
                        format!("spawn-kommando {i} nämner okänt komponentindex {idx}")
                    })?;
                    let bytes = r.take(comp.size_bytes()).with_context(|| {
                        format!("spawn-kommando {i}, komponent {:?}", comp.name)
                    })?;
                    components.push((idx, bytes.to_vec()));
                }
                commands.push(Command::Spawn { token, components });
            }
            k => bail!("kommando {i} har okänd kind {k}"),
        }
    }
    ensure!(
        r.0.is_empty(),
        "output-blobben har {} överflödiga bytes efter kommandona",
        r.0.len()
    );
    // Raderna ligger först: kapa bloben i stället för att kopiera dem.
    blob.truncate(rows_len);
    Ok(SystemOutput {
        rows: blob,
        commands,
    })
}
