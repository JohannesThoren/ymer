//! `GameRuntime`: den headless kärnan som kör ett spel – ingen fönster, ingen GPU.
//!
//! Läser `game.ron`, laddar spelmodulen (ABI v1, se `docs/abi.md`), bygger
//! typregistret och världen och spawnar startscenen. [`GameRuntime::step`] kör
//! modulens system mot världen: entiteter med systemets komponenter blir en
//! rows-blob, modulen skriver tillbaka värden och kommandon, runtimen tillämpar dem.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail, ensure};
use bevy_ecs::prelude::*;
use ymer_core::{AssetSource, ConsoleLog, Input, LogLevel, Time};
use ymer_scene::{DynamicComponent, Scene, TypeRegistry, register_builtin_types};
use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_core::keys;
use ymer_script::{Command, GameModule, HostApi, SystemDesc};

use crate::manifest::{GameManifest, MANIFEST_FILE};

pub mod codec {
    //! `DynamicValue` <-> ABI-bytes (little-endian, fälten i deklarationsordning, utan utfyllnad).
    //!
    //! ymer-script och ymer-scene har var sin `FieldType`; här matchas de på form,
    //! och schemat är alltid modulens `ComponentDesc`.

    use anyhow::{Result, bail, ensure};
    use ymer_scene::{DynamicFields, DynamicValue};
    use ymer_script::{ComponentDesc, FieldType, Scalar};

    /// Lägger komponentens fält sist i `out`. Fel om ett fält saknas eller har fel typ/längd.
    pub fn encode_component(
        desc: &ComponentDesc,
        value: &DynamicFields,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let start = out.len();
        for field in &desc.fields {
            let Some(v) = value.get(&field.name) else {
                out.truncate(start);
                bail!("komponenten {:?} saknar fältet {:?}", desc.name, field.name);
            };
            if let Err(err) = encode_value(field.ty, v, out) {
                out.truncate(start);
                return Err(err.context(format!("{}.{}", desc.name, field.name)));
            }
        }
        Ok(())
    }

    fn encode_value(ty: FieldType, v: &DynamicValue, out: &mut Vec<u8>) -> Result<()> {
        match (ty, v) {
            (FieldType::Scalar(Scalar::F32), DynamicValue::F32(x)) => {
                out.extend_from_slice(&x.to_le_bytes())
            }
            (FieldType::Scalar(Scalar::I32), DynamicValue::I32(x)) => {
                out.extend_from_slice(&x.to_le_bytes())
            }
            (FieldType::Scalar(Scalar::U32), DynamicValue::U32(x)) => {
                out.extend_from_slice(&x.to_le_bytes())
            }
            (FieldType::Scalar(Scalar::Bool), DynamicValue::Bool(x)) => {
                out.extend_from_slice(&u32::from(*x).to_le_bytes())
            }
            (FieldType::Array(Scalar::F32, n), DynamicValue::F32s(xs)) if xs.len() == n as usize => {
                xs.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
            }
            (FieldType::Array(Scalar::I32, n), DynamicValue::I32s(xs)) if xs.len() == n as usize => {
                xs.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
            }
            (FieldType::Array(Scalar::U32, n), DynamicValue::U32s(xs)) if xs.len() == n as usize => {
                xs.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
            }
            _ => bail!("värdet {v:?} passar inte fälttypen {ty}"),
        }
        Ok(())
    }

    /// Tolkar exakt `desc.size_bytes()` bytes. Fel längd ger fel, aldrig panik.
    pub fn decode_component(desc: &ComponentDesc, bytes: &[u8]) -> Result<DynamicFields> {
        ensure!(
            bytes.len() == desc.size_bytes(),
            "komponenten {:?} förväntar {} bytes, fick {}",
            desc.name,
            desc.size_bytes(),
            bytes.len()
        );
        let mut fields = DynamicFields::default();
        let mut at = 0;
        for field in &desc.fields {
            let size = field.ty.size_bytes();
            let chunk = &bytes[at..at + size];
            at += size;
            fields.set(&field.name, decode_value(field.ty, chunk));
        }
        Ok(fields)
    }

    fn words(chunk: &[u8]) -> impl Iterator<Item = [u8; 4]> + '_ {
        chunk.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]])
    }

    /// `chunk` har alltid exakt `ty.size_bytes()` bytes.
    fn decode_value(ty: FieldType, chunk: &[u8]) -> DynamicValue {
        match ty {
            FieldType::Scalar(Scalar::F32) => {
                DynamicValue::F32(f32::from_le_bytes(words(chunk).next().unwrap_or_default()))
            }
            FieldType::Scalar(Scalar::I32) => {
                DynamicValue::I32(i32::from_le_bytes(words(chunk).next().unwrap_or_default()))
            }
            FieldType::Scalar(Scalar::U32) => {
                DynamicValue::U32(u32::from_le_bytes(words(chunk).next().unwrap_or_default()))
            }
            FieldType::Scalar(Scalar::Bool) => DynamicValue::Bool(
                u32::from_le_bytes(words(chunk).next().unwrap_or_default()) != 0,
            ),
            FieldType::Array(Scalar::F32, _) => {
                DynamicValue::F32s(words(chunk).map(f32::from_le_bytes).collect())
            }
            FieldType::Array(Scalar::I32, _) => {
                DynamicValue::I32s(words(chunk).map(i32::from_le_bytes).collect())
            }
            // Bool-arrayer finns inte i ABI:t (FieldType::parse ger dem aldrig); behandla som u32.
            FieldType::Array(Scalar::U32 | Scalar::Bool, _) => {
                DynamicValue::U32s(words(chunk).map(u32::from_le_bytes).collect())
            }
        }
    }
}

/// Fröet om ingen anropar [`GameRuntime::set_seed`]: körningar är reproducerbara som standard.
const DEFAULT_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// Det modulen ser genom värdimporterna under ett `step`: en ögonblicksbild av
/// `Time` och `Input` plus den delade slumpgeneratorn (splitmix64).
struct FrameHost {
    time: f64,
    delta: f32,
    input: Input,
    rng: Arc<AtomicU64>,
}

impl HostApi for FrameHost {
    fn time_seconds(&self) -> f64 {
        self.time
    }
    fn delta_seconds(&self) -> f32 {
        self.delta
    }
    fn random_u32(&mut self) -> u32 {
        let state = self
            .rng
            .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
            .wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 32) as u32
    }
    fn key_down(&self, code: u32) -> bool {
        keys::web_codes(code).iter().any(|k| self.input.is_down(k))
    }
    fn key_pressed(&self, code: u32) -> bool {
        keys::web_codes(code).iter().any(|k| self.input.just_pressed(k))
    }
    fn mouse_position(&self) -> [f32; 2] {
        self.input.mouse_position.to_array()
    }
    fn mouse_down(&self, button: u32) -> bool {
        keys::mouse_button_name(button).is_some_and(|b| self.input.mouse_is_down(b))
    }
}

pub struct GameRuntime {
    manifest: GameManifest,
    rng: Arc<AtomicU64>,
    module: GameModule,
    registry: TypeRegistry,
    world: World,
    source: Arc<dyn AssetSource>,
}

impl GameRuntime {
    /// Läser `game.ron`, modulen och startscenen ur `source`.
    pub fn load(source: Arc<dyn AssetSource>) -> Result<GameRuntime> {
        let text = source
            .read_to_string(MANIFEST_FILE)
            .with_context(|| format!("kunde inte läsa {MANIFEST_FILE}"))?;
        let manifest = GameManifest::from_ron(&text)?;

        let wasm = source
            .read(&manifest.module)
            .with_context(|| format!("kunde inte läsa spelmodulen {:?}", manifest.module))?;
        let module = GameModule::load(&wasm)
            .with_context(|| format!("kunde inte ladda spelmodulen {:?}", manifest.module))?;

        let mut registry = TypeRegistry::new();
        register_builtin_types(&mut registry);
        for component in &module.description().components {
            let json = serde_json::to_value(component)?;
            registry
                .register_dynamic_json(&json)
                .with_context(|| format!("komponenten {:?} från modulen", component.name))?;
        }

        let mut world = World::new();
        world.insert_resource(Time::new());
        world.insert_resource(Input::default());
        world.insert_resource(ConsoleLog::default());

        let scene = Scene::load_from(source.as_ref(), &manifest.start_scene)
            .with_context(|| format!("kunde inte läsa startscenen {:?}", manifest.start_scene))?;
        scene
            .spawn_into(&mut world, &registry)
            .with_context(|| format!("kunde inte spawna startscenen {:?}", manifest.start_scene))?;

        Ok(GameRuntime {
            manifest,
            rng: Arc::new(AtomicU64::new(DEFAULT_SEED)),
            module,
            registry,
            world,
            source,
        })
    }

    /// Sätter fröet för `random_u32`. Samma frö ger samma talföljd, så en körning kan spelas om.
    pub fn set_seed(&mut self, seed: u64) {
        self.rng.store(seed, Ordering::Relaxed);
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn registry(&self) -> &TypeRegistry {
        &self.registry
    }

    /// Spelpaketet runtimen laddades från; fönstret läser texturer och modeller ur det.
    pub fn source(&self) -> &Arc<dyn AssetSource> {
        &self.source
    }

    pub fn module(&self) -> &GameModule {
        &self.module
    }

    pub fn manifest(&self) -> &GameManifest {
        &self.manifest
    }

    /// Kör modulens system i id-ordning, ett anrop per system. Handle-tabellen
    /// (index = ABI-entitets-id) byggs om inför varje system, eftersom ett
    /// tidigare systems kommandon kan ha spawnat eller tagit bort entiteter.
    /// Vid fel är världen orörd för det systemet; tidigare system är redan tillämpade.
    pub fn step(&mut self, dt: f32) -> Result<()> {
        // En ögonblicksbild per bildruta: alla system ser samma tid och samma indata.
        let host = FrameHost {
            time: f64::from(self.world.resource::<Time>().elapsed_seconds()),
            delta: dt,
            input: self.world.resource::<Input>().clone(),
            rng: Arc::clone(&self.rng),
        };
        self.module.set_host(Box::new(host));
        let mut systems: Vec<SystemDesc> = self.module.description().systems.clone();
        systems.sort_by_key(|s| s.id);
        for sys in &systems {
            let result = self.run_one(sys, dt);
            self.drain_logs();
            result.with_context(|| format!("systemet {:?} (id {})", sys.name, sys.id))?;
        }
        Ok(())
    }

    fn run_one(&mut self, sys: &SystemDesc, dt: f32) -> Result<()> {
        let desc = self.module.description().clone();
        let columns = desc.system_columns(sys)?;
        let names: Vec<&str> = columns
            .iter()
            .map(|&i| desc.components[i].name.as_str())
            .collect();

        // Handle-tabell i Entity-ordning, så att ordningen är stabil mellan körningar.
        let mut handles: Vec<Entity> = {
            let mut q = self.world.query::<(Entity, &DynamicComponent)>();
            q.iter(&self.world)
                .filter(|(_, dc)| names.iter().all(|n| dc.get(n).is_some()))
                .map(|(e, _)| e)
                .collect()
        };
        handles.sort();

        let mut builder = RowsBuilder::new();
        let mut payload_size = 0;
        for (handle, &entity) in handles.iter().enumerate() {
            let dc = self
                .world
                .get::<DynamicComponent>(entity)
                .context("entiteten förlorade sina dynamiska komponenter")?;
            let mut payload = Vec::new();
            for &ci in &columns {
                let comp = &desc.components[ci];
                let fields = dc.get(&comp.name).context("komponent saknas")?;
                codec::encode_component(comp, fields, &mut payload)?;
            }
            payload_size = payload.len();
            builder.push(handle as u32, &payload)?;
        }
        if handles.is_empty() {
            payload_size = columns.iter().map(|&i| desc.components[i].size_bytes()).sum();
        }
        let input = builder.finish();

        let output = self.module.run_system(sys.id, dt, &input)?;

        // Validera allt innan världen ändras.
        let rows = parse_rows(&output.rows, payload_size)?;
        ensure!(rows.len() == handles.len(), "modulen ändrade antalet rader");
        let mut row_updates = Vec::new();
        for (handle, (id, payload)) in rows.iter().enumerate() {
            ensure!(
                *id as usize == handle,
                "modulen ändrade entitets-id på rad {handle} till {id}"
            );
            let mut at = 0;
            for &ci in &columns {
                let comp = &desc.components[ci];
                let size = comp.size_bytes();
                if sys.writes.contains(&comp.name) {
                    let fields = codec::decode_component(comp, &payload[at..at + size])?;
                    row_updates.push((handle, comp.name.clone(), fields));
                }
                at += size;
            }
        }
        let mut despawns = Vec::new();
        let mut spawns = Vec::new();
        for command in &output.commands {
            match command {
                Command::Despawn { entity } => {
                    let Some(&e) = handles.get(*entity as usize) else {
                        bail!(
                            "modulen försökte ta bort entitet {entity}, men bara {} skickades",
                            handles.len()
                        );
                    };
                    despawns.push(e);
                }
                Command::Spawn { components } => {
                    let mut dc = DynamicComponent::default();
                    for (index, bytes) in components {
                        let comp = desc
                            .components
                            .get(*index as usize)
                            .with_context(|| format!("spawn nämner okänt komponentindex {index}"))?;
                        dc.insert(&comp.name, codec::decode_component(comp, bytes)?);
                    }
                    spawns.push(dc);
                }
            }
        }

        // Tillämpa: rader, sedan kommandon.
        for (handle, name, fields) in row_updates {
            if let Some(mut dc) = self.world.get_mut::<DynamicComponent>(handles[handle])
                && let Some(slot) = dc.get_mut(&name)
            {
                *slot = fields;
            }
        }
        for e in despawns {
            if let Ok(entity) = self.world.get_entity_mut(e) {
                entity.despawn();
            }
        }
        for dc in spawns {
            self.world.spawn(dc);
        }
        Ok(())
    }

    fn drain_logs(&mut self) {
        let logs = self.module.take_logs();
        if logs.is_empty() {
            return;
        }
        let mut console = self.world.resource_mut::<ConsoleLog>();
        for log in logs {
            let level = match log.level {
                0 => LogLevel::Error,
                1 => LogLevel::Warn,
                2 => LogLevel::Info,
                _ => LogLevel::Log,
            };
            console.push(level, log.text, "module");
        }
    }
}
