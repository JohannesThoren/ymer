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
    /// `(komponentindex, komponentbytes)`.
    Spawn {
        components: Vec<(u32, Vec<u8>)>,
    },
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

    /// Kör system `id` med en rows-blob (se [`crate::rows`]).
    pub fn run_system(&mut self, id: u32, dt: f32, rows: &[u8]) -> Result<SystemOutput> {
        self.description
            .system(id)
            .with_context(|| format!("modulen har inget system med id {id}"))?;
        let in_len = u32::try_from(rows.len()).context("rows-blobben är för stor")?;
        let ptr = self.guest.alloc(in_len)?;
        self.guest.write_memory(ptr, rows)?;
        let packed = self.guest.run_system(id, dt, ptr, in_len);
        // Indata ägs av runtimen att frigöra; gör det även om anropet felade.
        let freed = self.guest.dealloc(ptr, in_len);
        let packed = packed?;
        freed?;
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
            2 => {
                let n = r.u32().with_context(|| format!("spawn-kommando {i}"))?;
                let mut components = Vec::new();
                for _ in 0..n {
                    let idx = r.u32().with_context(|| format!("spawn-kommando {i}"))?;
                    let comp = desc.components.get(idx as usize).with_context(|| {
                        format!("spawn-kommando {i} nämner okänt komponentindex {idx}")
                    })?;
                    let bytes = r.take(comp.size_bytes()).with_context(|| {
                        format!("spawn-kommando {i}, komponent {:?}", comp.name)
                    })?;
                    components.push((idx, bytes.to_vec()));
                }
                commands.push(Command::Spawn { components });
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
