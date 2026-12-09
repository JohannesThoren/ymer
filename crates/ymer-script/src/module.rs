//! `GameModule`: laddar en spelmodul och kör dess system enligt ABI v1.

use anyhow::{Context, Result, bail, ensure};

use crate::description::Description;
use crate::engine::{Guest, WasmtimeGuest};
use crate::host::HostApi;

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
    description: Description,
}

impl GameModule {
    /// Laddar med standardgränser.
    pub fn load(wasm: &[u8]) -> Result<GameModule> {
        Self::load_with_limits(wasm, Limits::default())
    }

    pub fn load_with_limits(wasm: &[u8], limits: Limits) -> Result<GameModule> {
        Self::from_guest(Box::new(WasmtimeGuest::new(wasm, &limits)?))
    }

    fn from_guest(mut guest: Box<dyn Guest>) -> Result<GameModule> {
        let version = guest.abi_version()?;
        ensure!(
            version == 1,
            "modulen har ABI-version {version}, runtimen stöder bara version 1"
        );
        let packed = guest.describe()?;
        let json = read_packed(guest.as_mut(), packed)?;
        let description = Description::from_json(&json)?;
        Ok(GameModule { guest, description })
    }

    pub fn description(&self) -> &Description {
        &self.description
    }

    /// Byter ut det värden modulen når via importerna `time_seconds`, `random_u32`,
    /// `key_down` med flera. Utan anrop får modulen neutrala värden (noll, falskt).
    /// Värden ägs av modulen (wasm-motorns lagring kräver `'static`); den som kör
    /// ett spel sätter en ny ögonblicksbild före varje bildruta.
    pub fn set_host(&mut self, host: Box<dyn HostApi>) {
        self.guest.set_host(host);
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
        self.guest.spawned(token, entity)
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
        let in_len = u32::try_from(input.len()).context("UI-indatat är för stort")?;
        let ptr = self.guest.alloc(in_len)?;
        self.guest.write_memory(ptr, input)?;
        let packed = self.guest.run_ui(dt, ptr, in_len);
        let freed = self.guest.dealloc(ptr, in_len);
        let packed = packed?;
        freed?;
        let (optr, olen) = unpack(packed);
        if olen == 0 {
            return Ok(Some(Vec::new()));
        }
        let blob = self.guest.read_memory(optr, olen)?;
        self.guest.dealloc(optr, olen)?;
        Ok(Some(blob))
    }

    /// Kör system `id` med en rows-blob (se [`crate::rows`]).
    pub fn run_system(&mut self, id: u32, dt: f32, rows: &[u8]) -> Result<SystemOutput> {
        let name = self
            .description
            .system(id)
            .with_context(|| format!("modulen har inget system med id {id}"))?
            .name
            .clone();
        let in_len = u32::try_from(rows.len()).context("rows-blobben är för stor")?;
        let ptr = self.guest.alloc(in_len)?;
        self.guest.write_memory(ptr, rows)?;
        let packed = self.guest.run_system(id, dt, ptr, in_len);
        // Indata ägs av runtimen att frigöra; gör det även om anropet felade.
        let freed = self.guest.dealloc(ptr, in_len);
        let packed = packed?;
        freed?;
        // 0 är gästens svar på ett fel (den loggar orsaken); ingen bloc att läsa eller frigöra.
        if packed == 0 {
            bail!(
                "system {id} ({name:?}) failed inside the module (the reason is in the module's log)"
            );
        }
        let (optr, olen) = unpack(packed);
        let blob = self.guest.read_memory(optr, olen)?;
        self.guest.dealloc(optr, olen)?;
        parse_output(&self.description, &blob, rows.len())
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

fn parse_output(desc: &Description, blob: &[u8], rows_len: usize) -> Result<SystemOutput> {
    let mut r = Reader(blob);
    let rows = r
        .take(rows_len)
        .context("output-blobben är kortare än rows-delen")?
        .to_vec();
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
    Ok(SystemOutput { rows, commands })
}
