//! `GameRuntime`: den headless kärnan som kör ett spel – ingen fönster, ingen GPU.
//!
//! Läser `game.ron`, laddar spelmodulen (ABI v1, se `docs/abi.md`), bygger
//! typregistret och världen och spawnar startscenen. [`GameRuntime::step`] kör
//! modulens system mot världen: entiteter med systemets komponenter blir en
//! rows-blob, modulen skriver tillbaka värden och kommandon, runtimen tillämpar dem.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use bevy_ecs::prelude::*;
use ymer_core::keys;
use ymer_core::{
    AssetSource, ConsoleLog, GlobalTransform, Input, LogLevel, Sprite, Time, Transform,
};
use ymer_scene::{DynamicComponent, Scene, TypeRegistry, register_builtin_types};
use ymer_script::rows::{RowsBuilder, parse_rows};
use ymer_script::{
    Command, ENGINE_COMPONENT_FLAG, GameModule, HostApi, StorageFault, SystemDesc, UiInput,
    encode_ui_input,
};
use ymer_ui::Document;

use crate::game_ui::{GameUiView, SharedUi, UiShared, lock, parse_ui_tree};
use crate::manifest::{GameManifest, MANIFEST_FILE};
use crate::storage::{MemoryStorage, Storage};

pub mod codec {
    //! `DynamicValue` <-> ABI-bytes (little-endian, fälten i deklarationsordning, utan utfyllnad).
    //!
    //! ymer-script och ymer-scene har var sin `FieldType`; här matchas de på form,
    //! och schemat är alltid modulens `ComponentDesc`.

    use anyhow::{Result, bail, ensure};
    use ymer_scene::{DynamicFields, DynamicValue};
    use ymer_script::{ComponentDesc, FieldType, Scalar};

    use ymer_core::{Color, Quat, Sprite, Transform, Vec2, Vec3};

    fn put(out: &mut Vec<u8>, xs: &[f32]) {
        xs.iter()
            .for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
    }

    fn take_f32s<const N: usize>(bytes: &[u8], at: usize) -> [f32; N] {
        std::array::from_fn(|i| {
            let p = at + i * 4;
            f32::from_le_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]])
        })
    }

    fn take_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    /// `Transform` som 40 byte: translation f32x3, rotation f32x4 (x, y, z, w), scale f32x3.
    pub fn encode_transform(t: &Transform, out: &mut Vec<u8>) {
        put(out, &t.translation.to_array());
        put(out, &t.rotation.to_array());
        put(out, &t.scale.to_array());
    }

    /// Tolkar exakt 40 byte. Rotationen normaliseras; en nollängds eller icke-ändlig
    /// rotation är ett fel (annars skulle ett nollat fält förstöra entitetens transform).
    pub fn decode_transform(bytes: &[u8]) -> Result<Transform> {
        ensure!(
            bytes.len() == 40,
            "Transform förväntar 40 bytes, fick {}",
            bytes.len()
        );
        let rot = Quat::from_array(take_f32s::<4>(bytes, 12));
        let len = rot.length();
        ensure!(
            len.is_finite() && len > 0.0,
            "Transform.rotation är ingen giltig kvaternion: {rot:?}"
        );
        Ok(Transform {
            translation: Vec3::from_array(take_f32s::<3>(bytes, 0)),
            rotation: rot / len,
            scale: Vec3::from_array(take_f32s::<3>(bytes, 28)),
        })
    }

    /// `Sprite` utan texturen som 44 byte: size f32x2, color f32x4 (r, g, b, a),
    /// columns, rows, index (u32), flip_x, flip_y (bool som u32).
    pub fn encode_sprite(s: &Sprite, out: &mut Vec<u8>) {
        put(out, &s.size.to_array());
        put(out, &[s.color.r, s.color.g, s.color.b, s.color.a]);
        for v in [
            s.columns,
            s.rows,
            s.index,
            u32::from(s.flip_x),
            u32::from(s.flip_y),
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    /// Tolkar exakt 44 byte. Texturen ingår inte i ABI:t; anroparen anger den (den
    /// befintliga vid skrivning tillbaka, tom vid spawn). `columns` och `rows` blir minst 1.
    pub fn decode_sprite(bytes: &[u8], texture: &str) -> Result<Sprite> {
        ensure!(
            bytes.len() == 44,
            "Sprite förväntar 44 bytes, fick {}",
            bytes.len()
        );
        let [r, g, b, a] = take_f32s::<4>(bytes, 8);
        Ok(Sprite {
            texture: texture.to_string(),
            size: Vec2::from_array(take_f32s::<2>(bytes, 0)),
            color: Color { r, g, b, a },
            columns: take_u32(bytes, 24).max(1),
            rows: take_u32(bytes, 28).max(1),
            index: take_u32(bytes, 32),
            flip_x: take_u32(bytes, 36) != 0,
            flip_y: take_u32(bytes, 40) != 0,
        })
    }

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
            (FieldType::Array(Scalar::F32, n), DynamicValue::F32s(xs))
                if xs.len() == n as usize =>
            {
                xs.iter()
                    .for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
            }
            (FieldType::Array(Scalar::I32, n), DynamicValue::I32s(xs))
                if xs.len() == n as usize =>
            {
                xs.iter()
                    .for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
            }
            (FieldType::Array(Scalar::U32, n), DynamicValue::U32s(xs))
                if xs.len() == n as usize =>
            {
                xs.iter()
                    .for_each(|x| out.extend_from_slice(&x.to_le_bytes()))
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
            FieldType::Scalar(Scalar::Bool) => {
                DynamicValue::Bool(u32::from_le_bytes(words(chunk).next().unwrap_or_default()) != 0)
            }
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
    storage: SharedStorage,
}

/// The runtime's storage, shared with the host snapshot of each frame.
type SharedStorage = Arc<Mutex<Box<dyn Storage>>>;

fn storage_lock(storage: &SharedStorage) -> std::sync::MutexGuard<'_, Box<dyn Storage>> {
    storage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl HostApi for FrameHost {
    fn storage_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageFault> {
        storage_lock(&self.storage).read(key).map_err(|e| fault(&e))
    }
    fn storage_write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageFault> {
        storage_lock(&self.storage)
            .write(key, value)
            .map_err(|e| fault(&e))
    }
    fn storage_remove(&mut self, key: &str) -> Result<bool, StorageFault> {
        storage_lock(&self.storage)
            .remove(key)
            .map_err(|e| fault(&e))
    }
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
        keys::web_codes(code)
            .iter()
            .any(|k| self.input.just_pressed(k))
    }
    fn mouse_position(&self) -> [f32; 2] {
        self.input.mouse_position.to_array()
    }
    fn mouse_down(&self, button: u32) -> bool {
        keys::mouse_button_name(button).is_some_and(|b| self.input.mouse_is_down(b))
    }
}

/// Logs the detail of a storage failure; the module only gets the code.
fn fault(err: &crate::storage::StorageError) -> StorageFault {
    log::warn!("{err}");
    err.clone().into()
}

/// En kolumn i ett systems rows-blob.
enum Column {
    /// Modulens komponent (namn).
    Module(String),
    Transform,
    Sprite,
}

impl Column {
    fn of(desc: &ymer_script::Description, id: usize) -> Result<Column> {
        let comp = desc
            .component(id)
            .with_context(|| format!("okänt komponent-id {id}"))?;
        if id & ENGINE_COMPONENT_FLAG as usize == 0 {
            return Ok(Column::Module(comp.name.clone()));
        }
        match comp.name.as_str() {
            "Transform" => Ok(Column::Transform),
            "Sprite" => Ok(Column::Sprite),
            other => bail!("runtimen saknar kodning för motorkomponenten {other:?}"),
        }
    }
}

enum RowUpdate {
    Module(String, ymer_scene::DynamicFields),
    Transform(Transform),
    Sprite(Sprite),
}

/// Komponenterna i ett spawn-kommando, sorterade efter ägare.
#[derive(Default)]
struct Spawn {
    dynamic: DynamicComponent,
    has_dynamic: bool,
    transform: Option<Transform>,
    sprite: Option<Sprite>,
}

pub struct GameRuntime {
    manifest: GameManifest,
    rng: Arc<AtomicU64>,
    module: GameModule,
    registry: TypeRegistry,
    world: World,
    source: Arc<dyn AssetSource>,
    /// Modulens UI-träd och klicken på väg tillbaka; delas med [`GameUiView`].
    ui: SharedUi,
    storage: SharedStorage,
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
            ui: Arc::new(Mutex::new(UiShared::default())),
            storage: Arc::new(Mutex::new(Box::new(MemoryStorage::new()))),
        })
    }

    /// Replaces the storage behind the module's `storage_*` imports. The default is a
    /// [`MemoryStorage`], so nothing is kept after the process ends until a host (the
    /// runner) sets a [`crate::storage::FileStorage`].
    pub fn set_storage(&mut self, storage: Box<dyn Storage>) {
        *storage_lock(&self.storage) = storage;
    }

    /// The current world as a [`Scene`]: every entity with a component the registry knows
    /// (engine components and the module's dynamic ones) and the parent links between them.
    /// Resources (`Time`, `Input`, the console log) are not part of it, and neither is the
    /// module's own memory: a module keeps what it needs between frames in components.
    /// Scene ids are positions in the list, not entity handles.
    pub fn save_scene(&mut self) -> Scene {
        Scene::from_world(&mut self.world, &self.registry)
    }

    /// Replaces the scene content of the world with `scene` (resources stay). The new
    /// entities are spawned first; if that fails (for example a component no module has
    /// registered) they are removed again and the world is as it was, otherwise the old scene
    /// entities are removed. Entity handles change, which a module never sees.
    pub fn load_scene(&mut self, scene: Scene) -> Result<()> {
        let before: Vec<Entity> = self.world.iter_entities().map(|e| e.id()).collect();
        let spawned = scene.spawn_into(&mut self.world, &self.registry);
        if let Err(err) = spawned {
            let old: std::collections::HashSet<Entity> = before.iter().copied().collect();
            let stray: Vec<Entity> = self
                .world
                .iter_entities()
                .map(|e| e.id())
                .filter(|e| !old.contains(e))
                .collect();
            for entity in stray {
                let _ = self.world.try_despawn(entity);
            }
            return Err(err.context("could not load the scene"));
        }
        // Same rule as `clear_scene`: an entity is scene content if the registry knows a
        // component on it. Despawning a parent takes its children along, hence `try_despawn`.
        for entity in before {
            let is_scene = self
                .registry
                .iter()
                .any(|component| component.read(&self.world, entity).is_some());
            if is_scene {
                let _ = self.world.try_despawn(entity);
            }
        }
        Ok(())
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

    /// Advancerar `Time` med `dt` sekunder och kör sedan en bildruta: modulens system i
    /// id-ordning, ett anrop per system, och sist modulens UI (`ymer_ui`) om den har något.
    /// Modulen ser tiden *efter* advanceringen, som när fönstret tickar klockan före steget.
    /// Handle-tabellen (index = ABI-entitets-id) byggs om inför varje system, eftersom ett
    /// tidigare systems kommandon kan ha spawnat eller tagit bort entiteter.
    /// Vid fel är världen orörd för det systemet; tidigare system är redan tillämpade.
    pub fn step(&mut self, dt: f32) -> Result<()> {
        let delta = Duration::try_from_secs_f32(dt.max(0.0)).unwrap_or(Duration::ZERO);
        self.world.resource_mut::<Time>().advance_by(delta);
        self.run_frame(dt)
    }

    /// Som [`GameRuntime::step`], men för en värd som redan har tickat `Time` (fönstret gör
    /// det mot väggklockan): `Time` rörs inte och `dt` är dess senaste delta.
    pub fn step_ticked(&mut self) -> Result<()> {
        let dt = self.world.resource::<Time>().delta_seconds();
        self.run_frame(dt)
    }

    fn run_frame(&mut self, dt: f32) -> Result<()> {
        // En ögonblicksbild per bildruta: alla system ser samma tid och samma indata.
        let host = FrameHost {
            time: f64::from(self.world.resource::<Time>().elapsed_seconds()),
            delta: dt,
            input: self.world.resource::<Input>().clone(),
            rng: Arc::clone(&self.rng),
            storage: Arc::clone(&self.storage),
        };
        self.module.set_host(Box::new(host));
        let mut systems: Vec<SystemDesc> = self.module.description().systems.clone();
        systems.sort_by_key(|s| s.id);
        for sys in &systems {
            let result = self.run_one(sys, dt);
            self.drain_logs();
            result.with_context(|| format!("systemet {:?} (id {})", sys.name, sys.id))?;
        }
        let ui = self.run_ui(dt);
        self.drain_logs();
        ui
    }

    /// Anropar `ymer_ui` med klicken sedan förra bildrutan och byter ut UI-trädet. Ett
    /// ogiltigt träd är ett fel och det förra trädet ligger kvar.
    fn run_ui(&mut self, dt: f32) -> Result<()> {
        if !self.module.has_ui() {
            return Ok(());
        }
        let (clicked, viewport) = {
            let mut ui = lock(&self.ui);
            (std::mem::take(&mut ui.clicks), ui.viewport)
        };
        let screen = self
            .world
            .get_resource::<ymer_core::Screen>()
            .map_or([0.0, 0.0], |s| [s.size.x, s.size.y]);
        let viewport = viewport.unwrap_or(screen);
        let scale = if viewport[0] > 0.0 && screen[0] > 0.0 {
            screen[0] / viewport[0]
        } else {
            1.0
        };
        let blob = encode_ui_input(&UiInput {
            viewport,
            scale,
            clicked: &clicked,
        });
        let out = self.module.run_ui(dt, &blob).context("ymer_ui")?;
        let document = match out {
            None => return Ok(()),
            Some(json) if json.is_empty() => None,
            Some(json) => Some(Document::new(
                parse_ui_tree(&json).context("ymer_ui lämnade ett ogiltigt UI-träd")?,
            )),
        };
        lock(&self.ui).document = document;
        Ok(())
    }

    /// Modulens senaste UI-träd (helskärms-`stack` med modulens toppnoder), om den visar något.
    pub fn ui_document(&self) -> Option<Document> {
        lock(&self.ui).document.clone()
    }

    /// Vyn fönstret ritar. Den delar tillstånd med runtimen: klick som den ser levereras
    /// till modulens `ymer_ui` i nästa `step`. Kan klonas fritt.
    pub fn ui_view(&self) -> GameUiView {
        GameUiView {
            shared: Arc::clone(&self.ui),
        }
    }

    /// Lägger ett klick på nod `id` i kön, som om vyn sett det (för headless och tester).
    pub fn queue_ui_click(&mut self, id: impl Into<String>) {
        lock(&self.ui).clicks.push(id.into());
    }

    /// Klick som väntar på nästa `step`.
    pub fn pending_ui_clicks(&self) -> Vec<String> {
        lock(&self.ui).clicks.clone()
    }

    /// Vyns storlek i logiska punkter, om fönstret eller [`GameRuntime::set_ui_viewport`] gett den.
    pub fn ui_viewport(&self) -> Option<[f32; 2]> {
        lock(&self.ui).viewport
    }

    /// Anger vyns storlek utan fönster (headless). Fönstret skriver över den varje bildruta.
    pub fn set_ui_viewport(&mut self, size: [f32; 2]) {
        lock(&self.ui).viewport = Some(size);
    }

    fn run_one(&mut self, sys: &SystemDesc, dt: f32) -> Result<()> {
        let desc = self.module.description().clone();
        let columns = desc.system_columns(sys)?;
        let cols: Vec<Column> = columns
            .iter()
            .map(|&id| Column::of(&desc, id))
            .collect::<Result<_>>()?;

        // Handle-tabell i Entity-ordning, så att ordningen är stabil mellan körningar.
        // Utan kolumner gäller som förut: entiteter med dynamiska komponenter.
        let mut handles: Vec<Entity> = self
            .world
            .iter_entities()
            .filter(|e| {
                if cols.is_empty() {
                    return e.contains::<DynamicComponent>();
                }
                cols.iter().all(|c| match c {
                    Column::Module(name) => e
                        .get::<DynamicComponent>()
                        .is_some_and(|dc| dc.get(name).is_some()),
                    Column::Transform => e.contains::<Transform>(),
                    Column::Sprite => e.contains::<Sprite>(),
                })
            })
            .map(|e| e.id())
            .collect();
        handles.sort();

        let mut builder = RowsBuilder::new();
        let mut payload_size = 0;
        for (handle, &entity) in handles.iter().enumerate() {
            let e = self.world.entity(entity);
            let mut payload = Vec::new();
            for (col, &id) in cols.iter().zip(&columns) {
                match col {
                    Column::Module(name) => {
                        let comp = desc.component(id).context("komponent saknas")?;
                        let dc = e
                            .get::<DynamicComponent>()
                            .context("entiteten förlorade sina dynamiska komponenter")?;
                        let fields = dc.get(name).context("komponent saknas")?;
                        codec::encode_component(comp, fields, &mut payload)?;
                    }
                    Column::Transform => codec::encode_transform(
                        e.get::<Transform>().context("Transform saknas")?,
                        &mut payload,
                    ),
                    Column::Sprite => codec::encode_sprite(
                        e.get::<Sprite>().context("Sprite saknas")?,
                        &mut payload,
                    ),
                }
            }
            payload_size = payload.len();
            builder.push(handle as u32, &payload)?;
        }
        if handles.is_empty() {
            payload_size = columns
                .iter()
                .map(|&i| desc.component(i).map_or(0, |c| c.size_bytes()))
                .sum();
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
            for (col, &cid) in cols.iter().zip(&columns) {
                let comp = desc.component(cid).context("komponent saknas")?;
                let size = comp.size_bytes();
                let bytes = &payload[at..at + size];
                if sys.writes.contains(&comp.name) {
                    row_updates.push((
                        handle,
                        match col {
                            Column::Module(name) => RowUpdate::Module(
                                name.clone(),
                                codec::decode_component(comp, bytes)?,
                            ),
                            Column::Transform => {
                                RowUpdate::Transform(codec::decode_transform(bytes)?)
                            }
                            // Texturen följer med: den finns inte i ABI:t, så den läses från entiteten.
                            Column::Sprite => {
                                let texture = self
                                    .world
                                    .get::<Sprite>(handles[handle])
                                    .map(|s| s.texture.clone())
                                    .unwrap_or_default();
                                RowUpdate::Sprite(codec::decode_sprite(bytes, &texture)?)
                            }
                        },
                    ));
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
                    let mut spawn = Spawn::default();
                    for (index, bytes) in components {
                        let comp = desc.component(*index as usize).with_context(|| {
                            format!("spawn nämner okänt komponentindex {index}")
                        })?;
                        if index & ENGINE_COMPONENT_FLAG != 0 {
                            match Column::of(&desc, *index as usize)? {
                                Column::Transform => {
                                    spawn.transform = Some(codec::decode_transform(bytes)?)
                                }
                                Column::Sprite => {
                                    spawn.sprite = Some(codec::decode_sprite(bytes, "")?)
                                }
                                Column::Module(_) => {
                                    unreachable!("motorindex ger aldrig en modulkolumn")
                                }
                            }
                        } else {
                            spawn
                                .dynamic
                                .insert(&comp.name, codec::decode_component(comp, bytes)?);
                            spawn.has_dynamic = true;
                        }
                    }
                    spawns.push(spawn);
                }
            }
        }

        // Tillämpa: rader, sedan kommandon.
        for (handle, update) in row_updates {
            let entity = handles[handle];
            match update {
                RowUpdate::Module(name, fields) => {
                    if let Some(mut dc) = self.world.get_mut::<DynamicComponent>(entity)
                        && let Some(slot) = dc.get_mut(&name)
                    {
                        *slot = fields;
                    }
                }
                RowUpdate::Transform(new) => {
                    if let Some(mut t) = self.world.get_mut::<Transform>(entity)
                        && *t != new
                    {
                        *t = new;
                    }
                }
                RowUpdate::Sprite(new) => {
                    if let Some(mut s) = self.world.get_mut::<Sprite>(entity)
                        && *s != new
                    {
                        *s = new;
                    }
                }
            }
        }
        for e in despawns {
            if let Ok(entity) = self.world.get_entity_mut(e) {
                entity.despawn();
            }
        }
        for spawn in spawns {
            let mut entity = self.world.spawn_empty();
            // En spawn utan några komponenter ger som förut en tom DynamicComponent.
            if spawn.has_dynamic || (spawn.transform.is_none() && spawn.sprite.is_none()) {
                entity.insert(spawn.dynamic);
            }
            if let Some(t) = spawn.transform {
                // Som vid scenladdning: GlobalTransform räknas ut av propagate_transforms.
                entity.insert((t, GlobalTransform::default()));
            }
            if let Some(s) = spawn.sprite {
                entity.insert(s);
            }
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
