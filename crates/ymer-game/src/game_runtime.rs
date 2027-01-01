//! `GameRuntime`: den headless kärnan som kör ett spel – ingen fönster, ingen GPU.
//!
//! Läser `game.ron`, laddar spelmodulen (ABI v1, se `docs/abi.md`), bygger
//! typregistret och världen och spawnar startscenen. [`GameRuntime::step`] kör
//! modulens system mot världen: entiteter med systemets komponenter blir en
//! rows-blob, modulen skriver tillbaka värden och kommandon, runtimen tillämpar dem.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use bevy_ecs::component::ComponentId;
use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryBuilder;
use ymer_core::keys;
use ymer_core::{
    AssetSource, Camera, Collider, ConsoleLog, GlobalTransform, Input, LogLevel, RigidBody, Sprite,
    TileLayer, Time, Transform, Ui,
};
use ymer_mod::ModPack;
use ymer_scene::{DynamicComponent, Scene, TypeRegistry, register_builtin_types};
use ymer_script::rows::parse_rows;
use ymer_script::{
    Command, ENGINE_COMPONENT_FLAG, GameModule, HostApi, Limits, QueryDesc, ScenePath,
    StorageFault, SystemDesc, UiInput, WasmEngine, encode_ui_input,
};
use ymer_ui::Document;

use crate::game_ui::{
    GameUiView, SharedUi, UiShared, anchor_of, compose_screens, lock, module_screen,
    parse_ui_tree_anchored,
};
use crate::launch::LaunchArgs;
use crate::manifest::{GameManifest, MANIFEST_FILE};
use crate::net::{NetBackend, NetHub};
use crate::platform::Platform;
use crate::storage::{MemoryStorage, Storage};

/// Slumpgeneratorns tillstånd (splitmix64), delat mellan runtimen och värdens ögonblicksbild. En
/// mutex i stället för `AtomicU64`: 3DS (ARMv6K) har inga 64-bitars atomics i std. Samma
/// talföljd som förut.
struct RngState(Mutex<u64>);

impl RngState {
    fn new(seed: u64) -> Self {
        RngState(Mutex::new(seed))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, u64> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn store(&self, seed: u64) {
        *self.lock() = seed;
    }

    /// Som `AtomicU64::fetch_add` (med omslag): ger värdet före tillägget.
    fn fetch_add(&self, delta: u64) -> u64 {
        let mut state = self.lock();
        let before = *state;
        *state = before.wrapping_add(delta);
        before
    }
}

pub mod codec {
    //! `DynamicValue` <-> ABI-bytes (little-endian, fälten i deklarationsordning, utan utfyllnad).
    //!
    //! ymer-script och ymer-scene har var sin `FieldType`; här matchas de på form,
    //! och schemat är alltid modulens `ComponentDesc`.

    use anyhow::{Context, Result, bail, ensure};
    use bevy_ecs::entity::Entity;
    use ymer_scene::{DynamicFields, DynamicValue};
    use ymer_script::{ComponentDesc, FieldType, Scalar};

    use ymer_core::{
        Camera, Collider, Color, Quat, RigidBody, Sprite, TileLayer, Transform, Ui, UiAnchor, Vec2,
        Vec3,
    };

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

    /// `Camera` som 32 byte: orthographic (bool som u32), ortho_height, fov_y_radians,
    /// z_near, z_far (f32), priority (i32), pixels_per_unit, scale_mode (u32, E-34). En
    /// modul från före E-34 får de första 24 byten (anroparen kortar raden).
    pub fn encode_camera(c: &Camera, out: &mut Vec<u8>) {
        out.extend_from_slice(&u32::from(c.orthographic).to_le_bytes());
        put(out, &[c.ortho_height, c.fov_y_radians, c.z_near, c.z_far]);
        out.extend_from_slice(&c.priority.to_le_bytes());
        out.extend_from_slice(&c.pixels_per_unit.to_le_bytes());
        out.extend_from_slice(&c.scale_mode.to_le_bytes());
    }

    /// Tolkar 32 byte, eller 24 byte från en modul från före E-34: då behåller
    /// `pixels_per_unit` och `scale_mode` värdena i `base` (kamerans nuvarande, eller
    /// standard vid spawn).
    pub fn decode_camera(bytes: &[u8], base: &Camera) -> Result<Camera> {
        ensure!(
            bytes.len() == 32 || bytes.len() == 24,
            "Camera förväntar 32 bytes (24 före E-34), fick {}",
            bytes.len()
        );
        let [ortho_height, fov_y_radians, z_near, z_far] = take_f32s::<4>(bytes, 4);
        let (pixels_per_unit, scale_mode) = if bytes.len() == 32 {
            (take_u32(bytes, 24), take_u32(bytes, 28))
        } else {
            (base.pixels_per_unit, base.scale_mode)
        };
        Ok(Camera {
            orthographic: take_u32(bytes, 0) != 0,
            ortho_height,
            fov_y_radians,
            z_near,
            z_far,
            priority: take_u32(bytes, 20) as i32,
            pixels_per_unit,
            scale_mode,
        })
    }

    /// E-15: `Collider` som 24 byte: half_extents, offset (f32x3 var).
    pub fn encode_collider(c: &Collider, out: &mut Vec<u8>) {
        put(out, &c.half_extents.to_array());
        put(out, &c.offset.to_array());
    }

    /// Tolkar exakt 24 byte; en halv storlek som är negativ eller inte ändlig är fel.
    pub fn decode_collider(bytes: &[u8]) -> Result<Collider> {
        ensure!(
            bytes.len() == 24,
            "Collider förväntar 24 bytes, fick {}",
            bytes.len()
        );
        let half = Vec3::from(take_f32s::<3>(bytes, 0));
        let offset = Vec3::from(take_f32s::<3>(bytes, 12));
        ensure!(
            half.is_finite() && half.min_element() >= 0.0,
            "Collider.half_extents måste vara ändliga och >= 0, fick {half}"
        );
        Ok(Collider {
            half_extents: half,
            offset,
        })
    }

    /// E-15: `RigidBody` som 20 byte: velocity (f32x3), gravity_scale (f32), grounded (bool).
    pub fn encode_rigid_body(b: &RigidBody, out: &mut Vec<u8>) {
        put(out, &b.velocity.to_array());
        put(out, &[b.gravity_scale]);
        out.extend_from_slice(&u32::from(b.grounded).to_le_bytes());
    }

    /// Tolkar exakt 20 byte.
    pub fn decode_rigid_body(bytes: &[u8]) -> Result<RigidBody> {
        ensure!(
            bytes.len() == 20,
            "RigidBody förväntar 20 bytes, fick {}",
            bytes.len()
        );
        let [x, y, z, gravity_scale] = take_f32s::<4>(bytes, 0);
        Ok(RigidBody {
            velocity: Vec3::new(x, y, z),
            gravity_scale,
            grounded: take_u32(bytes, 16) != 0,
        })
    }

    /// E-30: `Ui` som 16 byte: source (handtag, anroparen ger det), visible (bool), layer (i32),
    /// anchor (u32, 0 till 8).
    pub fn encode_ui(ui: &Ui, source: u32, out: &mut Vec<u8>) {
        out.extend_from_slice(&source.to_le_bytes());
        out.extend_from_slice(&u32::from(ui.visible).to_le_bytes());
        out.extend_from_slice(&ui.layer.to_le_bytes());
        out.extend_from_slice(&ui.anchor.index().to_le_bytes());
    }

    /// Tolkar exakt 16 byte. Handtaget i `source` (byte 0) slår anroparen upp; här blir
    /// `source` det namn anroparen ger. Ett ankare utanför 0 till 8 är fel.
    pub fn decode_ui(bytes: &[u8], source: String) -> Result<Ui> {
        ensure!(
            bytes.len() == 16,
            "Ui förväntar 16 bytes, fick {}",
            bytes.len()
        );
        let anchor = take_u32(bytes, 12);
        Ok(Ui {
            source,
            visible: take_u32(bytes, 4) != 0,
            layer: take_u32(bytes, 8) as i32,
            anchor: UiAnchor::from_index(anchor)
                .with_context(|| format!("Ui.anchor måste vara 0 till 8, fick {anchor}"))?,
        })
    }

    /// Handtaget i en `Ui`-kolumn (byte 0 till 4).
    pub fn ui_source(bytes: &[u8]) -> u32 {
        take_u32(bytes, 0)
    }

    /// E-16: 584 byte: kolumner, rader, 16 handtag (`id_for` ger dem) och en byte per ruta. Ett
    /// lager ur en scenfil som inte ryms i kolumnen är ett fel.
    pub fn encode_tile_layer(
        t: &TileLayer,
        id_for: &mut dyn FnMut(&str) -> u32,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        ensure!(
            t.textures.len() <= TileLayer::MAX_TEXTURES && t.cells.len() <= TileLayer::MAX_CELLS,
            "TileLayer med {} bilder och {} rutor ryms inte i kolumnen (högst {} och {})",
            t.textures.len(),
            t.cells.len(),
            TileLayer::MAX_TEXTURES,
            TileLayer::MAX_CELLS
        );
        out.extend_from_slice(&t.columns.to_le_bytes());
        out.extend_from_slice(&t.rows.to_le_bytes());
        for i in 0..TileLayer::MAX_TEXTURES {
            let id = t.textures.get(i).map_or(0, |name| id_for(name));
            out.extend_from_slice(&id.to_le_bytes());
        }
        let end = out.len() + TileLayer::MAX_CELLS;
        out.extend_from_slice(&t.cells);
        out.resize(end, 0);
        Ok(())
    }

    /// Tolkar exakt 584 byte; `name_of` slår upp handtagen. Oanvända platser sist (0) följer
    /// inte med. Fler rutor än som ryms, eller en ruta vars bild inte finns, är ett fel.
    pub fn decode_tile_layer(
        bytes: &[u8],
        name_of: &dyn Fn(u32) -> Result<String>,
    ) -> Result<TileLayer> {
        const CELLS: usize = 8 + 4 * TileLayer::MAX_TEXTURES;
        ensure!(
            bytes.len() == CELLS + TileLayer::MAX_CELLS,
            "TileLayer förväntar {} bytes, fick {}",
            CELLS + TileLayer::MAX_CELLS,
            bytes.len()
        );
        let (columns, rows) = (take_u32(bytes, 0), take_u32(bytes, 4));
        let count = columns.checked_mul(rows).map_or(usize::MAX, |n| n as usize);
        ensure!(
            count <= TileLayer::MAX_CELLS,
            "TileLayer: {columns} x {rows} rutor ryms inte (högst {})",
            TileLayer::MAX_CELLS
        );
        let handles: Vec<u32> = (0..TileLayer::MAX_TEXTURES)
            .map(|i| take_u32(bytes, 8 + 4 * i))
            .collect();
        let used = handles.iter().rposition(|&h| h != 0).map_or(0, |i| i + 1);
        let cells = bytes[CELLS..CELLS + count].to_vec();
        if let Some(bad) = cells.iter().find(|&&c| usize::from(c) > used) {
            bail!("TileLayer: en ruta har bild {bad}, men lagret har {used} bilder");
        }
        Ok(TileLayer {
            columns,
            rows,
            textures: handles[..used]
                .iter()
                .map(|&h| name_of(h))
                .collect::<Result<_>>()?,
            cells,
        })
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
    /// Ett `entity`-fält kräver [`encode_component_refs`].
    pub fn encode_component(
        desc: &ComponentDesc,
        value: &DynamicFields,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        encode_component_refs(desc, value, out, &mut |_| {
            bail!("entitetsfält kräver entitets-id:n (encode_component_refs)")
        })
    }

    /// Som [`encode_component`]; `refs` ger ABI-id:t för ett `entity`-fälts värde (0 för ingen).
    pub fn encode_component_refs(
        desc: &ComponentDesc,
        value: &DynamicFields,
        out: &mut Vec<u8>,
        refs: &mut dyn FnMut(Option<Entity>) -> Result<u32>,
    ) -> Result<()> {
        let start = out.len();
        for field in &desc.fields {
            let Some(v) = value.get(&field.name) else {
                out.truncate(start);
                bail!("komponenten {:?} saknar fältet {:?}", desc.name, field.name);
            };
            let done = match (field.ty, v) {
                (FieldType::Entity, DynamicValue::Entity(e)) => {
                    refs(*e).map(|id| out.extend_from_slice(&id.to_le_bytes()))
                }
                _ => encode_value(field.ty, v, out),
            };
            if let Err(err) = done {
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
    /// Ett `entity`-fält kräver [`decode_component_refs`].
    pub fn decode_component(desc: &ComponentDesc, bytes: &[u8]) -> Result<DynamicFields> {
        decode_component_refs(desc, bytes, &mut |_| {
            bail!("entitetsfält kräver entitets-id:n (decode_component_refs)")
        })
    }

    /// Som [`decode_component`]; `refs` slår upp ett `entity`-fälts ABI-id (0 är ingen entitet).
    pub fn decode_component_refs(
        desc: &ComponentDesc,
        bytes: &[u8],
        refs: &mut dyn FnMut(u32) -> Result<Option<Entity>>,
    ) -> Result<DynamicFields> {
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
            let value = if field.ty == FieldType::Entity {
                let id = take_u32(chunk, 0);
                DynamicValue::Entity(
                    refs(id).with_context(|| format!("{}.{}", desc.name, field.name))?,
                )
            } else {
                decode_value(field.ty, chunk)
            };
            fields.set(&field.name, value);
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
            // Avkodas av `decode_component_refs`, som har id-tabellen.
            FieldType::Entity => DynamicValue::Entity(None),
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
    rng: Arc<RngState>,
    storage: SharedStorage,
    /// Prepended to every storage key: a mod module's keys live under `mod.<id>.`.
    key_prefix: Option<String>,
    /// E-2: spelets filer (mods ovanpå), skrivskyddat.
    source: Arc<dyn AssetSource>,
    /// E-1: texturhandtagen (samma tabell som kolumnen `SpriteTexture` använder).
    textures: SharedTextures,
    /// E-18: startargumenten.
    launch: Arc<LaunchArgs>,
    /// E-18: väggklockan vid bildrutans början.
    unix_seconds: u64,
    platform: Platform,
    /// E-14: pekaren var över en UI-nod som tar klick (`DocumentFocus`).
    ui_pointer: bool,
    /// E-13: ett textfält i UI:t hade tangentbordet; då är `text_input` tom.
    keyboard_captured: bool,
    /// E-14: den aktiva kamerans vy, om det finns en kamera och en fönsterstorlek.
    view: Option<ScreenView>,
    /// E-10: scenbyten, sparningar och instansieringar som väntar.
    scenes: SharedScenes,
    /// E-10: entitets-id-räknaren (`scene_spawn` reserverar sitt id i förväg).
    next_id: Arc<AtomicU32>,
    /// E-11, E-12: spelmodulens nät; `None` för modmoduler (de har inget nät).
    net: Option<SharedNet>,
    /// E-17: modlistan och var valen sparas.
    mods: SharedMods,
    /// E-17: bara spelmodulen får välja mods (`mods_set_enabled`).
    may_choose_mods: bool,
    /// E-15: kolliderarna vid bildrutans början (`overlap_aabb`, `raycast`, `move_aabb`).
    collision: Arc<crate::collision::CollisionWorld>,
}

/// E-17: alla mods som värden känner till och var spelarens val sparas.
pub(crate) struct ModCatalog {
    infos: Vec<crate::mods::ModInfo>,
    choices: Box<dyn crate::mods::ModChoices>,
}

type SharedMods = Arc<Mutex<ModCatalog>>;

fn mods_lock(m: &SharedMods) -> std::sync::MutexGuard<'_, ModCatalog> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// E-11, E-12: spelmodulens nät, delat med värdens ögonblicksbild.
type SharedNet = Arc<Mutex<NetHub>>;

fn net_lock(net: &SharedNet) -> std::sync::MutexGuard<'_, NetHub> {
    net.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// E-10: det modulen bett om med `scene_*`. Byte och sparning görs i slutet av bildrutan,
/// instansieringar direkt efter systemet som bad om dem.
#[derive(Default)]
pub(crate) struct SceneRequests {
    /// Den senaste `scene_load` (textform, scen).
    load: Option<(String, Scene)>,
    /// Lagringsnycklar (med modets prefix) att spara världen under.
    saves: Vec<String>,
    spawns: Vec<SceneSpawn>,
    /// Den laddade scenens namn (`scene_current`).
    current: String,
    /// E-20: ljudönskemål i anropsordning, hämtas av plattformen med `take_audio`.
    audio: Vec<crate::audio::AudioCommand>,
}

struct SceneSpawn {
    /// Det reserverade id:t som scenens första rot får.
    id: u32,
    /// Förälderns id; 0 = ingen.
    parent: u32,
    path: String,
    scene: Scene,
}

type SharedScenes = Arc<Mutex<SceneRequests>>;

fn scenes_lock(s: &SharedScenes) -> std::sync::MutexGuard<'_, SceneRequests> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl FrameHost {
    /// Läser och tolkar en scen; felet är importens kod (-1 saknas, -5 ingen scen, -6 lagringsfel).
    fn read_scene(&self, path: &ScenePath) -> Result<Scene, i32> {
        let bytes = match path {
            ScenePath::Asset(p) => self.source.read(p).map_err(|_| -1)?,
            ScenePath::Storage(k) => match storage_lock(&self.storage).read(&self.key(k)) {
                Ok(Some(v)) => v,
                Ok(None) => return Err(-1),
                Err(err) => {
                    log::warn!("{err}");
                    return Err(-6);
                }
            },
        };
        let parsed = std::str::from_utf8(&bytes)
            .map_err(anyhow::Error::from)
            .and_then(Scene::from_ron);
        parsed.map_err(|err| {
            log::warn!("{}: not a scene: {err:#}", path.as_text());
            -5
        })
    }
}

/// E-14: det `screen_to_world` behöver: inversen av kamerans vy-projektion och fönstrets
/// storlek i pixlar.
#[derive(Clone, Copy)]
struct ScreenView {
    inverse: ymer_core::Mat4,
    size: ymer_core::Vec2,
}

impl ScreenView {
    /// Den aktiva kameran (samma val som ritningen) med transformen räknad ur `Transform`-
    /// kedjan, så att en kamera som flyttats sedan förra ritningen räknas där den är nu.
    fn of(world: &mut World) -> Option<ScreenView> {
        let size = world.get_resource::<ymer_core::Screen>()?.size;
        if !(size.x > 0.0 && size.y > 0.0) {
            return None;
        }
        let (entity, camera, _) = crate::render::active_camera(world)?;
        let mut camera_world = ymer_core::Mat4::IDENTITY;
        let mut cursor = Some(entity);
        // Föräldrakedjan är cykelfri (E-9), gränsen är bara ett skydd.
        for _ in 0..4096 {
            let Some(e) = cursor else { break };
            let Some(t) = world.get::<Transform>(e) else {
                break;
            };
            camera_world = t.matrix() * camera_world;
            cursor = world.get::<ChildOf>(e).map(|c| c.0);
        }
        // E-34: samma vy som ritas, med pixellägets snappning.
        let view_proj = camera.view_projection(camera_world, size.x, size.y);
        let inverse = view_proj.inverse();
        inverse.is_finite().then_some(ScreenView { inverse, size })
    }

    /// Där linjen genom pixeln möter planet z = 0; punkten på närplanet om linjen är
    /// parallell med planet.
    fn world_point(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        use ymer_core::Vec3;
        let ndc_x = 2.0 * x / self.size.x - 1.0;
        let ndc_y = 1.0 - 2.0 * y / self.size.y;
        let near = self.inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
        let far = self.inverse.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        let dir = far - near;
        let point = if dir.z.abs() > 1e-6 * dir.length() {
            near + dir * (-near.z / dir.z)
        } else {
            near
        };
        point.is_finite().then(|| point.to_array())
    }
}

impl FrameHost {
    fn key(&self, key: &str) -> String {
        match &self.key_prefix {
            Some(prefix) => format!("{prefix}{key}"),
            None => key.to_string(),
        }
    }
}

/// The runtime's storage, shared with the host snapshot of each frame.
type SharedStorage = Arc<Mutex<Box<dyn Storage>>>;

fn storage_lock(storage: &SharedStorage) -> std::sync::MutexGuard<'_, Box<dyn Storage>> {
    storage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl HostApi for FrameHost {
    fn net_connect(&mut self, url: &str) -> u32 {
        self.net.as_ref().map_or(0, |n| net_lock(n).connect(url))
    }
    fn net_state(&mut self, handle: u32) -> u32 {
        self.net
            .as_ref()
            .map_or(ymer_script::NET_CLOSED, |n| net_lock(n).state(handle))
    }
    fn net_send(&mut self, handle: u32, frame: &[u8]) -> i32 {
        self.net.as_ref().map_or(ymer_script::NET_UNKNOWN, |n| {
            net_lock(n).send(handle, frame)
        })
    }
    fn net_peek(&mut self, handle: u32) -> Result<Option<usize>, i32> {
        self.net
            .as_ref()
            .map_or(Err(ymer_script::NET_UNKNOWN), |n| net_lock(n).peek(handle))
    }
    fn net_pop(&mut self, handle: u32) -> Option<Vec<u8>> {
        net_lock(self.net.as_ref()?).pop(handle)
    }
    fn net_close(&mut self, handle: u32) {
        if let Some(n) = &self.net {
            net_lock(n).close(handle);
        }
    }
    fn http_start(&mut self, call: ymer_script::HttpCall) -> u32 {
        self.net
            .as_ref()
            .map_or(0, |n| net_lock(n).http_start(call))
    }
    fn http_peek(&mut self, id: u32) -> Result<Option<usize>, i32> {
        self.net
            .as_ref()
            .map_or(Err(ymer_script::NET_UNKNOWN), |n| net_lock(n).http_peek(id))
    }
    fn http_take(&mut self, id: u32) -> Option<Vec<u8>> {
        net_lock(self.net.as_ref()?).http_take(id)
    }
    fn http_cancel(&mut self, id: u32) {
        if let Some(n) = &self.net {
            net_lock(n).http_cancel(id);
        }
    }
    fn texture_id(&mut self, name: &str) -> u32 {
        if !self.source.exists(name) {
            return 0;
        }
        textures_lock(&self.textures).id_for(name)
    }
    fn asset_read(&self, path: &str) -> Option<Vec<u8>> {
        self.source.read(path).ok()
    }
    fn asset_exists(&self, path: &str) -> bool {
        self.source.exists(path)
    }
    fn asset_list(&self, prefix: &str) -> Vec<String> {
        // `AssetSource::list` tar en katalog för lösa filer; listan filtreras på hela
        // strängprefixet av importen.
        let dir = prefix.rfind('/').map_or("", |i| &prefix[..=i]);
        self.source.list(dir, "")
    }
    fn storage_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageFault> {
        storage_lock(&self.storage)
            .read(&self.key(key))
            .map_err(|e| fault(&e))
    }
    fn storage_write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageFault> {
        let key = self.key(key);
        storage_lock(&self.storage)
            .write(&key, value)
            .map_err(|e| fault(&e))
    }
    fn storage_remove(&mut self, key: &str) -> Result<bool, StorageFault> {
        let key = self.key(key);
        storage_lock(&self.storage)
            .remove(&key)
            .map_err(|e| fault(&e))
    }
    fn launch_arg(&self, key: &str) -> Option<String> {
        self.launch.get(key).map(str::to_string)
    }
    fn unix_seconds(&self) -> u64 {
        self.unix_seconds
    }
    fn platform(&self) -> u32 {
        self.platform.code()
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
            .fetch_add(0x9E37_79B9_7F4A_7C15)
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
    fn mouse_pressed(&self, button: u32) -> bool {
        keys::mouse_button_name(button).is_some_and(|b| self.input.mouse_just_pressed(b))
    }
    fn mouse_wheel(&self) -> [f32; 2] {
        self.input.wheel().to_array()
    }
    fn ui_has_pointer(&self) -> bool {
        self.ui_pointer
    }
    fn scene_load(&mut self, path: &ScenePath) -> i32 {
        match self.read_scene(path) {
            Ok(scene) => {
                scenes_lock(&self.scenes).load = Some((path.as_text(), scene));
                0
            }
            Err(code) => code,
        }
    }
    fn audio_play(&mut self, channel: u32, name: &str, volume_pct: u32, looping: bool) {
        let mut r = scenes_lock(&self.scenes);
        // Gränsen skyddar mot en modul som ropar varje bildruta utan att plattformen hämtar kön.
        if r.audio.len() < 256 {
            r.audio.push(crate::audio::AudioCommand::Play {
                channel,
                name: name.to_string(),
                volume_pct,
                looping,
            });
        }
    }
    fn audio_stop(&mut self, channel: u32) {
        let mut r = scenes_lock(&self.scenes);
        if r.audio.len() < 256 {
            r.audio.push(crate::audio::AudioCommand::Stop { channel });
        }
    }
    fn scene_save(&mut self, path: &ScenePath) -> i32 {
        let ScenePath::Storage(key) = path else {
            return -3;
        };
        let key = self.key(key);
        scenes_lock(&self.scenes).saves.push(key);
        0
    }
    fn scene_spawn(&mut self, path: &ScenePath, parent: u32) -> u32 {
        // Ett id som aldrig delats ut är fel redan nu; om föräldern finns avgörs när den skapas.
        if parent != 0 && parent >= self.next_id.load(Ordering::Relaxed) {
            return 0;
        }
        let Ok(scene) = self.read_scene(path) else {
            return 0;
        };
        if !scene.entities.iter().any(|e| e.parent.is_none()) {
            return 0;
        }
        let id = reserve_id(&self.next_id);
        scenes_lock(&self.scenes).spawns.push(SceneSpawn {
            id,
            parent,
            path: path.as_text(),
            scene,
        });
        id
    }
    fn scene_current(&self) -> String {
        scenes_lock(&self.scenes).current.clone()
    }
    fn text_input(&self) -> String {
        if self.keyboard_captured {
            return String::new();
        }
        self.input.typed_text().to_string()
    }
    fn collider_count(&self) -> usize {
        self.collision.len()
    }
    fn overlap_aabb(&self, center: [f32; 2], half: [f32; 2]) -> Vec<u32> {
        self.collision.overlap(center, half)
    }
    fn raycast(&self, origin: [f32; 2], dir: [f32; 2], max: f32) -> Option<ymer_script::RayHit> {
        self.collision.raycast(origin, dir, max)
    }
    fn move_aabb(&self, center: [f32; 2], half: [f32; 2], delta: [f32; 2]) -> ([f32; 2], u32) {
        self.collision.move_aabb(center, half, delta)
    }
    fn mods_list(&self) -> String {
        crate::mods::mods_list_json(&mods_lock(&self.mods).infos)
    }
    fn mods_digest(&self) -> (u32, [u8; 32]) {
        crate::mods::mods_digest(&mods_lock(&self.mods).infos)
    }
    fn mods_set_enabled(&mut self, id: &str, on: bool) -> i32 {
        if !self.may_choose_mods {
            return -6;
        }
        let mut catalog = mods_lock(&self.mods);
        let Some(index) = catalog.infos.iter().position(|m| m.id == id) else {
            return -1;
        };
        match catalog.choices.set_enabled(id, on) {
            Ok(()) => {
                catalog.infos[index].enabled = on;
                0
            }
            Err(err) => {
                log::error!("mod {id}: could not store the choice: {err}");
                -6
            }
        }
    }
    fn screen_to_world(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        if !(x.is_finite() && y.is_finite()) {
            return None;
        }
        self.view.as_ref()?.world_point(x, y)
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
    /// E-9: bevys `ChildOf`.
    Parent,
    /// E-3: `ymer_core::Camera`.
    Camera,
    /// E-1: `Sprite.texture` som handtag.
    SpriteTexture,
    /// E-15: `ymer_core::Collider`.
    Collider,
    /// E-15: `ymer_core::RigidBody`.
    RigidBody,
    /// E-30: `ymer_core::Ui` (källan som handtag).
    Ui,
    /// E-16: `ymer_core::TileLayer` (bilderna som handtag).
    TileLayer,
}

/// Namnen i världen för en moduls komponenter, efter modulens komponentindex. Spelmodulens
/// komponenter heter som de deklareras; en modmoduls egna blir `<mod-id>/<Namn>`, och dess
/// `game:<Namn>` pekar på spelets `<Namn>`.
struct Names(Vec<String>);

impl Names {
    fn game(desc: &ymer_script::Description) -> Names {
        Names(desc.components.iter().map(|c| c.name.clone()).collect())
    }

    fn of_mod(id: &str, desc: &ymer_script::Description) -> Names {
        Names(
            desc.components
                .iter()
                .map(|c| match c.name.strip_prefix(GAME_PREFIX) {
                    Some(game) => game.to_string(),
                    None => format!("{id}/{}", c.name),
                })
                .collect(),
        )
    }
}

/// En modmodul deklarerar spelets `public`-komponent `Namn` som `game:Namn`.
const GAME_PREFIX: &str = "game:";

impl Column {
    /// Bevy-komponenten som avgör om en entitet har kolumnen (E-33): en modulkomponents
    /// markör, annars motorkomponenten.
    fn component_id(&self, world: &mut World) -> ComponentId {
        match self {
            Column::Module(name) => ymer_scene::module_marker(world, name),
            Column::Transform => world.register_component::<Transform>(),
            Column::Sprite | Column::SpriteTexture => world.register_component::<Sprite>(),
            Column::Parent => world.register_component::<ChildOf>(),
            Column::Camera => world.register_component::<Camera>(),
            Column::Collider => world.register_component::<Collider>(),
            Column::RigidBody => world.register_component::<RigidBody>(),
            Column::Ui => world.register_component::<Ui>(),
            Column::TileLayer => world.register_component::<TileLayer>(),
        }
    }

    fn of(desc: &ymer_script::Description, names: &Names, id: usize) -> Result<Column> {
        let comp = desc
            .component(id)
            .with_context(|| format!("okänt komponent-id {id}"))?;
        if id & ENGINE_COMPONENT_FLAG as usize == 0 {
            return Ok(Column::Module(names.0[id].clone()));
        }
        match comp.name.as_str() {
            "Transform" => Ok(Column::Transform),
            "Sprite" => Ok(Column::Sprite),
            "Parent" => Ok(Column::Parent),
            "Camera" => Ok(Column::Camera),
            "SpriteTexture" => Ok(Column::SpriteTexture),
            "Collider" => Ok(Column::Collider),
            "RigidBody" => Ok(Column::RigidBody),
            "Ui" => Ok(Column::Ui),
            "TileLayer" => Ok(Column::TileLayer),
            other => bail!("runtimen saknar kodning för motorkomponenten {other:?}"),
        }
    }
}

enum RowUpdate {
    Module(String, ymer_scene::DynamicFields),
    Transform(Transform),
    Sprite(Sprite),
    /// Ny förälder; `None` tar bort den.
    Parent(Option<Entity>),
    Camera(Camera),
    /// E-1: nytt texturnamn för spriten.
    SpriteTexture(String),
    Collider(Collider),
    RigidBody(RigidBody),
    Ui(Ui),
    TileLayer(TileLayer),
}

/// Komponenterna i ett spawn-kommando, sorterade efter ägare.
#[derive(Default)]
struct Spawn {
    /// Kind 3 (E-8): rapporteras med `ymer_spawned` när entiteten finns.
    token: Option<u32>,
    dynamic: DynamicComponent,
    has_dynamic: bool,
    transform: Option<Transform>,
    sprite: Option<Sprite>,
    parent: Option<Entity>,
    camera: Option<Camera>,
    collider: Option<Collider>,
    body: Option<RigidBody>,
    /// E-30: en skärm.
    ui: Option<Ui>,
    /// E-16: ett rutlager.
    tiles: Option<TileLayer>,
    /// E-1: texturnamnet ur `SpriteTexture`, läggs på spawnens `Sprite`.
    texture: Option<String>,
}

pub struct GameRuntime {
    /// Wasm-motorn för spelmodulen och modmodulerna.
    engine: WasmEngine,
    /// E-35: plattformen (`platform`, och vems filer `source` ger).
    platform: Platform,
    manifest: GameManifest,
    rng: Arc<RngState>,
    module: GameModule,
    /// Spelmodulens komponentnamn i världen.
    names: Names,
    registry: TypeRegistry,
    world: World,
    source: Arc<dyn AssetSource>,
    /// Modulens UI-träd och klicken på väg tillbaka; delas med [`GameUiView`].
    ui: SharedUi,
    storage: SharedStorage,
    /// Modmoduler som körs, i mod-id-ordning.
    mods: Vec<ModInstance>,
    /// En rad per mod med modul (laddad eller avstängd), i mod-id-ordning.
    mod_reports: Vec<ModLoadReport>,
    /// Stabila entitets-id:n som modulerna ser (delas av spelets och modernas moduler).
    ids: AbiIds,
    /// E-18: startargumenten (`launch_arg`).
    launch: Arc<LaunchArgs>,
    /// E-10: modulens scenönskemål och den laddade scenens namn.
    scenes: SharedScenes,
    /// E-11, E-12: spelmodulens nät (handtag, köer, gränser, tillåtna scheman).
    net: SharedNet,
    /// E-17: modlistan (`mods_list`, `mods_digest`) och var valen sparas.
    mod_catalog: SharedMods,
    /// E-33: frågornas bevy-frågor (arketypindex), per filter.
    queries: QueryCache,
    /// System med `every` > 1: (ägare, system-id) -> (bildrutor sedan senaste körning, ihopsummerad dt).
    every_state: HashMap<(usize, u32), (u32, f32)>,
    /// Tiden per del av senaste bildrutan (se [`GameRuntime::frame_profile`]).
    profile: Vec<PhaseTime>,
}

/// En del av en bildruta och vad den kostade: `module_ms` är tid i modulen (anrop med
/// värdfunktioner), `engine_ms` resten (rader, kommandon, ögonblicksbilder, UI-tolkning).
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseTime {
    pub name: String,
    pub engine_ms: f64,
    pub module_ms: f64,
    /// Modulens bränsle i den här delen (se `GameModule::fuel_spent`).
    pub fuel: u64,
}

/// Mäter en del av bildrutan: väggklocka minus den tid modulen räknat.
struct PhaseClock {
    start: std::time::Instant,
    module: Duration,
    fuel: u64,
}

impl PhaseClock {
    fn start(module: &GameModule) -> Self {
        PhaseClock {
            start: std::time::Instant::now(),
            module: module.module_time(),
            fuel: module.fuel_spent(),
        }
    }

    fn stop(self, name: impl Into<String>, module: &GameModule) -> PhaseTime {
        let total = self.start.elapsed();
        let in_module = module.module_time().saturating_sub(self.module);
        PhaseTime {
            name: name.into(),
            engine_ms: total.saturating_sub(in_module).as_secs_f64() * 1000.0,
            module_ms: in_module.as_secs_f64() * 1000.0,
            fuel: module.fuel_spent().saturating_sub(self.fuel),
        }
    }
}

/// Läget för en modmodul.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModState {
    Loaded,
    /// Avstängd, med orsaken (den nämner modet).
    Disabled(String),
}

/// Vad som hände med ett mods modul vid laddning eller senare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModLoadReport {
    pub id: String,
    pub state: ModState,
}

struct ModInstance {
    id: String,
    module: GameModule,
    names: Names,
}

impl GameRuntime {
    /// E-20: ljudkommandon sedan förra anropet, i ordning. Plattformen skickar dem till en
    /// [`crate::audio::AudioPlayer`].
    pub fn take_audio(&mut self) -> Vec<crate::audio::AudioCommand> {
        std::mem::take(&mut scenes_lock(&self.scenes).audio)
    }

    /// E-20: en tillgångsfil ur spelets källa (för ljudfiler).
    pub fn asset_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.source.read(path).ok()
    }

    /// Läser `game.ron`, modulen och startscenen ur `source`, utan mods.
    pub fn load(source: Arc<dyn AssetSource>) -> Result<GameRuntime> {
        Self::load_with_mods(source, &[])
    }

    /// Som [`GameRuntime::load`], men laddar också modmodulerna i `mods` (se
    /// [`GameRuntime::load_mods`]) *före* startscenen, så att den får innehålla modens
    /// komponenter (`<mod-id>/<Namn>`). En modul som inte går att ladda stänger bara av
    /// sig själv; se [`GameRuntime::mod_status`]. Mods ska redan ligga i `source` som
    /// filer (`OverlayAssets`); här läses bara deras moduler.
    pub fn load_with_mods(source: Arc<dyn AssetSource>, mods: &[ModPack]) -> Result<GameRuntime> {
        Self::load_with_engine(source, mods, WasmEngine::default())
    }

    /// Som [`GameRuntime::load_with_mods`], med en vald wasm-motor för spelmodulen och
    /// modmodulerna (se [`WasmEngine`]; ABI och beteende är desamma).
    pub fn load_with_engine(
        source: Arc<dyn AssetSource>,
        mods: &[ModPack],
        engine: WasmEngine,
    ) -> Result<GameRuntime> {
        Self::load_for_platform(source, mods, engine, Platform::Native)
    }

    /// E-35: som [`GameRuntime::load_with_engine`], på en viss plattform: modulen ser dess kod i
    /// `platform`, och plattformens egna filer (`platform/3ds/...`, se [`crate::platform`]) går
    /// före spelets vanliga för allt som läses.
    pub fn load_for_platform(
        source: Arc<dyn AssetSource>,
        mods: &[ModPack],
        engine: WasmEngine,
        platform: Platform,
    ) -> Result<GameRuntime> {
        let source = platform.assets(source);
        let text = source
            .read_to_string(MANIFEST_FILE)
            .with_context(|| format!("kunde inte läsa {MANIFEST_FILE}"))?;
        let manifest = GameManifest::from_ron(&text)?;

        let wasm = source
            .read(&manifest.module)
            .with_context(|| format!("kunde inte läsa spelmodulen {:?}", manifest.module))?;
        let module = GameModule::load_with_engine(&wasm, Limits::default(), engine)
            .with_context(|| format!("kunde inte ladda spelmodulen {:?}", manifest.module))?;

        let mut registry = TypeRegistry::new();
        register_builtin_types(&mut registry);
        for component in &module.description().components {
            ensure!(
                !component.name.contains(['/', ':']),
                "komponentnamnet {:?} i spelmodulen får inte innehålla '/' eller ':' (reserverade för mods)",
                component.name
            );
            let json = serde_json::to_value(component)?;
            registry
                .register_dynamic_json(&json)
                .with_context(|| format!("komponenten {:?} från modulen", component.name))?;
        }

        let mut world = World::new();
        world.insert_resource(Time::new());
        world.insert_resource(Input::default());
        world.insert_resource(ConsoleLog::default());

        let net = Arc::new(Mutex::new(NetHub::new(
            crate::net::default_backend(),
            manifest.net.clone(),
        )));
        let mut runtime = GameRuntime {
            engine,
            platform,
            manifest,
            rng: Arc::new(RngState::new(DEFAULT_SEED)),
            names: Names::game(module.description()),
            module,
            registry,
            world,
            source,
            ui: Arc::new(Mutex::new(UiShared::default())),
            storage: Arc::new(Mutex::new(Box::new(MemoryStorage::new()))),
            mods: Vec::new(),
            mod_reports: Vec::new(),
            ids: AbiIds::default(),
            launch: Arc::new(LaunchArgs::default()),
            scenes: SharedScenes::default(),
            net,
            mod_catalog: Arc::new(Mutex::new(ModCatalog {
                infos: mods
                    .iter()
                    .map(|p| crate::mods::ModInfo::of(p, true))
                    .collect(),
                choices: Box::new(crate::mods::MemoryModChoices::default()),
            })),
            queries: QueryCache::default(),
            every_state: HashMap::new(),
            profile: Vec::new(),
        };
        runtime.load_mods(mods);

        let start = runtime.manifest.start_scene.clone();
        let scene = Scene::load_from(runtime.source.as_ref(), &start)
            .with_context(|| format!("kunde inte läsa startscenen {start:?}"))?;
        scene
            .spawn_into(&mut runtime.world, &runtime.registry)
            .with_context(|| format!("kunde inte spawna startscenen {start:?}"))?;
        scenes_lock(&runtime.scenes).current = start;
        Ok(runtime)
    }

    /// Laddar modmodulerna i `mods` (de utan `module` i `mod.json` är bara data och hoppas
    /// över), i mod-id-ordning, var och en i en egen sandlåda med standardgränser. Se
    /// `docs/mods.md`, "Mods with code". En modul som inte går att ladda loggas som fel,
    /// stängs av och påverkar varken spelet eller andra mods. Returnerar en rapport per
    /// mod med modul.
    pub fn load_mods(&mut self, mods: &[ModPack]) -> Vec<ModLoadReport> {
        self.load_mods_with_limits(mods, Limits::default())
    }

    /// Som [`GameRuntime::load_mods`] med egna gränser (bränsle och minne per anrop).
    pub fn load_mods_with_limits(
        &mut self,
        mods: &[ModPack],
        limits: Limits,
    ) -> Vec<ModLoadReport> {
        let mut packs: Vec<&ModPack> = mods
            .iter()
            .filter(|p| p.manifest.module.is_some())
            .collect();
        packs.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        let mut reports = Vec::new();
        for pack in packs {
            let id = &pack.manifest.id;
            let result = if self.mod_reports.iter().any(|r| &r.id == id) {
                Err(anyhow::anyhow!(
                    "a module for this mod id is already loaded"
                ))
            } else {
                self.load_one_mod(pack, limits)
            };
            let state = match result {
                Ok(instance) => {
                    log::info!("mod {id}: module loaded");
                    self.mods.push(instance);
                    ModState::Loaded
                }
                Err(err) => {
                    let why = format!("mod {id}: {err:#}");
                    log::error!("{why} (the mod's module is disabled)");
                    ModState::Disabled(why)
                }
            };
            let report = ModLoadReport {
                id: id.clone(),
                state,
            };
            // Ett upprepat id lämnar den första rapporten orörd.
            if !self.mod_reports.iter().any(|r| &r.id == id) {
                self.mod_reports.push(report.clone());
            }
            reports.push(report);
        }
        self.mods.sort_by(|a, b| a.id.cmp(&b.id));
        self.mod_reports.sort_by(|a, b| a.id.cmp(&b.id));
        reports
    }

    /// Läget för varje mods modul (laddad eller avstängd, med orsak), i mod-id-ordning.
    /// Mods utan modul finns inte med.
    pub fn mod_status(&self) -> &[ModLoadReport] {
        &self.mod_reports
    }

    fn load_one_mod(&mut self, pack: &ModPack, limits: Limits) -> Result<ModInstance> {
        let id = &pack.manifest.id;
        let path = pack
            .manifest
            .module
            .as_deref()
            .context("mod.json has no module")?;
        // Bara modets egna filer: ett annat mod kan inte skugga modulen.
        let wasm = pack
            .files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, bytes)| bytes.as_slice())
            .with_context(|| format!("the module file {path:?} is not in the mod"))?;
        let module = GameModule::load_with_engine(wasm, limits, self.engine)
            .with_context(|| format!("could not load the module {path:?}"))?;

        // Granska allt innan något registreras.
        let desc = module.description();
        let game = self.module.description();
        for component in &desc.components {
            if let Some(name) = component.name.strip_prefix(GAME_PREFIX) {
                let theirs = game
                    .components
                    .iter()
                    .find(|c| c.name == name)
                    .with_context(|| {
                        format!(
                            "it uses the game component {name:?}, which the game does not declare"
                        )
                    })?;
                ensure!(
                    theirs.public,
                    "it uses the game component {name:?}, which is not public \
                     (the game must mark it \"public\": true in its description)"
                );
                ensure!(
                    theirs.fields == component.fields,
                    "its declaration of the game component {name:?} has a different schema than the game's"
                );
            } else {
                ensure!(
                    !component.name.contains(['/', ':']),
                    "the component name {:?} may not contain '/' or ':'",
                    component.name
                );
            }
        }
        let names = Names::of_mod(id, desc);
        for (component, world_name) in desc.components.iter().zip(&names.0) {
            if component.name.starts_with(GAME_PREFIX) {
                continue;
            }
            ensure!(
                self.registry.get(world_name).is_none(),
                "the component {world_name:?} is already registered"
            );
        }
        for (component, world_name) in desc.components.iter().zip(&names.0) {
            if component.name.starts_with(GAME_PREFIX) {
                continue;
            }
            let mut json = serde_json::to_value(component)?;
            json["name"] = serde_json::Value::String(world_name.clone());
            self.registry
                .register_dynamic_json(&json)
                .with_context(|| format!("the component {:?}", component.name))?;
        }
        Ok(ModInstance {
            id: id.clone(),
            module,
            names,
        })
    }

    /// Stänger av modet `index` i `self.mods` efter ett fel under körning.
    fn disable_mod(&mut self, index: usize, why: String) {
        let instance = self.mods.remove(index);
        let why = format!("mod {}: {why}", instance.id);
        log::error!("{why} (the mod's module is disabled)");
        if let Some(report) = self.mod_reports.iter_mut().find(|r| r.id == instance.id) {
            report.state = ModState::Disabled(why);
        }
    }

    /// E-15: kolliderarna som kollisionsfrågorna ser just nu (en ögonblicksbild; varje
    /// bildruta tar en ny i början). Samma frågor som modulens importer, som rena funktioner.
    pub fn collision_world(&mut self) -> crate::collision::CollisionWorld {
        let ids = &mut self.ids;
        crate::collision::CollisionWorld::of(&mut self.world, |_, e| ids.id_of(e))
    }

    /// Id:t som modulerna ser för `entity` (delas ut nu om den inte har något); 0 om den inte
    /// finns.
    pub fn entity_id(&mut self, entity: Entity) -> u32 {
        abi_ref(&self.world, &mut self.ids, Some(entity))
    }

    /// E-17: alla mods som modulen ser i `mods_list` (även avstängda) och som `mods_digest`
    /// räknar över (de aktiva). Från början de mods som runtimen laddades med, alla aktiva;
    /// runnern sätter sin lista ur `mods/` (`runner::prepare_mods`).
    pub fn set_mod_catalog(&mut self, mods: Vec<crate::mods::ModInfo>) {
        mods_lock(&self.mod_catalog).infos = mods;
    }

    /// E-17: listan med modulens val (`enabled`) inräknade, i den ordning den sattes.
    pub fn mod_catalog(&self) -> Vec<crate::mods::ModInfo> {
        let mut infos = mods_lock(&self.mod_catalog).infos.clone();
        infos.sort_by(|a, b| a.id.cmp(&b.id));
        infos
    }

    /// E-17: var `mods_set_enabled` sparar valet. Standard: bara i minnet.
    pub fn set_mod_choices(&mut self, choices: Box<dyn crate::mods::ModChoices>) {
        mods_lock(&self.mod_catalog).choices = choices;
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
        spawn_scene_atomic(&mut self.world, &self.registry, &scene)
            .context("could not load the scene")?;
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

    /// E-11, E-12: var spelmodulens nät går. Standard är [`NativeNet`] (det riktiga nätet över
    /// `ymer-net`); tester sätter en [`crate::net::LoopbackNet`]. Gäller nya anslutningar och
    /// förfrågningar. Vilka scheman som får användas står i `game.ron` (`net`).
    pub fn set_net_backend(&mut self, backend: Box<dyn NetBackend>) {
        net_lock(&self.net).set_backend(backend);
    }

    /// E-18: startargumenten som modulen läser med `launch_arg` (runnern ger kommandoradens
    /// `--nyckel värde`). Gäller från nästa `step`. Standard: inga.
    pub fn set_launch_args(&mut self, args: LaunchArgs) {
        self.launch = Arc::new(args);
    }

    /// Startargumenten (se [`GameRuntime::set_launch_args`]).
    pub fn launch_args(&self) -> &LaunchArgs {
        &self.launch
    }

    /// E-10: namnet på den laddade scenen: startscenen, sedan sökvägen i den senaste
    /// `scene_load` som lyckades (`storage:<nyckel>` för en sparad scen). [`GameRuntime::load_scene`]
    /// ändrar det inte.
    pub fn current_scene(&self) -> String {
        scenes_lock(&self.scenes).current.clone()
    }

    /// E-10: sparningar och scenbyte som modulerna bett om, i slutet av bildrutan: först
    /// sparningarna (världen som den är nu), sedan bytet. Fel stoppar inte spelet; de loggas
    /// (och syns i konsolen) och världen lämnas som den var.
    fn apply_scene_requests(&mut self) {
        // Instansieringar som `ymer_ui` bad om (systemens är redan gjorda).
        apply_scene_spawns(&mut self.world, &self.registry, &mut self.ids, &self.scenes);
        let (saves, load) = {
            let mut r = scenes_lock(&self.scenes);
            (std::mem::take(&mut r.saves), r.load.take())
        };
        if !saves.is_empty() {
            match self.save_scene().to_ron() {
                Ok(text) => {
                    for key in saves {
                        let written = storage_lock(&self.storage).write(&key, text.as_bytes());
                        if let Err(err) = written {
                            runtime_error(&mut self.world, format!("scene_save {key:?}: {err}"));
                        }
                    }
                }
                Err(err) => runtime_error(&mut self.world, format!("scene_save: {err:#}")),
            }
        }
        if let Some((path, scene)) = load {
            match self.load_scene(scene) {
                Ok(()) => scenes_lock(&self.scenes).current = path,
                Err(err) => runtime_error(&mut self.world, format!("scene_load {path:?}: {err:#}")),
            }
        }
    }

    /// Sätter fröet för `random_u32`. Samma frö ger samma talföljd, så en körning kan spelas om.
    pub fn set_seed(&mut self, seed: u64) {
        self.rng.store(seed);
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

    /// Spelmodulen, t.ex. för att spela in dess anrop (`GameModule::start_trace`).
    pub fn module_mut(&mut self) -> &mut GameModule {
        &mut self.module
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
        let time = f64::from(self.world.resource::<Time>().elapsed_seconds());
        let input = self.world.resource::<Input>().clone();
        let textures = Arc::clone(&self.ids.textures);
        let unix_seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let focus = self
            .world
            .get_resource::<crate::doc::DocumentFocus>()
            .copied()
            .unwrap_or_default();
        let view = ScreenView::of(&mut self.world);
        {
            // Önskemål från en bildruta som avbröts av ett fel gäller inte längre.
            let mut r = scenes_lock(&self.scenes);
            r.load = None;
            r.saves.clear();
            r.spawns.clear();
        }
        let scenes = Arc::clone(&self.scenes);
        let next_id = Arc::clone(&self.ids.next);
        // Det som kommit sedan förra bildrutan når modulen nu.
        net_lock(&self.net).pump();
        let net = Arc::clone(&self.net);
        // E-15: en ögonblicksbild av kolliderarna; alla system i bildrutan ser samma.
        let mut profile = Vec::new();
        let clock = PhaseClock::start(&self.module);
        self.ids.prune(&self.world);
        profile.push(clock.stop("(ids prune)", &self.module));
        let clock = PhaseClock::start(&self.module);
        let collision = Arc::new(self.collision_world());
        profile.push(clock.stop("(kollisionsbild)", &self.module));
        let host = |key_prefix: Option<String>| FrameHost {
            time,
            delta: dt,
            input: input.clone(),
            rng: Arc::clone(&self.rng),
            storage: Arc::clone(&self.storage),
            source: Arc::clone(&self.source),
            textures: Arc::clone(&textures),
            launch: Arc::clone(&self.launch),
            unix_seconds,
            platform: self.platform,
            ui_pointer: focus.pointer_over,
            keyboard_captured: focus.keyboard_captured,
            view,
            scenes: Arc::clone(&scenes),
            next_id: Arc::clone(&next_id),
            net: key_prefix.is_none().then(|| Arc::clone(&net)),
            mods: Arc::clone(&self.mod_catalog),
            may_choose_mods: key_prefix.is_none(),
            collision: Arc::clone(&collision),
            key_prefix,
        };
        self.module.set_host(Box::new(host(None)));
        let desc = self.module.description_arc();
        let mut systems: Vec<&SystemDesc> = desc.systems.iter().collect();
        systems.sort_by_key(|s| s.id);
        for sys in systems {
            let Some(sys_dt) = due(&mut self.every_state, 0, sys, dt) else {
                continue;
            };
            let clock = PhaseClock::start(&self.module);
            let result = run_one(
                &mut self.world,
                &mut self.module,
                &self.names,
                sys,
                sys_dt,
                &mut self.ids,
                &mut self.queries,
            );
            drain_logs(&mut self.world, &mut self.module, "module");
            result.with_context(|| format!("systemet {:?} (id {})", sys.name, sys.id))?;
            apply_scene_spawns(&mut self.world, &self.registry, &mut self.ids, &self.scenes);
            profile.push(clock.stop(sys.name.clone(), &self.module));
        }

        // Modmoduler efter spelets, i mod-id-ordning. Ett fel stänger av just den modulen.
        let mut failed = Vec::new();
        for (index, instance) in self.mods.iter_mut().enumerate() {
            let prefix = format!("mod.{}.", instance.id);
            instance.module.set_host(Box::new(host(Some(prefix))));
            let desc = instance.module.description_arc();
            let mut systems: Vec<&SystemDesc> = desc.systems.iter().collect();
            systems.sort_by_key(|s| s.id);
            for sys in systems {
                let Some(sys_dt) = due(&mut self.every_state, index + 1, sys, dt) else {
                    continue;
                };
                let result = run_one(
                    &mut self.world,
                    &mut instance.module,
                    &instance.names,
                    sys,
                    sys_dt,
                    &mut self.ids,
                    &mut self.queries,
                );
                drain_logs(
                    &mut self.world,
                    &mut instance.module,
                    &format!("mod:{}", instance.id),
                );
                apply_scene_spawns(&mut self.world, &self.registry, &mut self.ids, &self.scenes);
                if let Err(err) = result {
                    failed.push((
                        index,
                        format!("system {:?} (id {}): {err:#}", sys.name, sys.id),
                    ));
                    break;
                }
            }
        }
        for (index, why) in failed.into_iter().rev() {
            self.disable_mod(index, why);
        }

        let clock = PhaseClock::start(&self.module);
        let ui = self.run_ui(dt);
        drain_logs(&mut self.world, &mut self.module, "module");
        profile.push(clock.stop("(ymer_ui + UI)", &self.module));
        let clock = PhaseClock::start(&self.module);
        self.apply_scene_requests();
        // Det modulen köade den här bildrutan skickas nu.
        net_lock(&self.net).pump();
        profile.push(clock.stop("(scener, nät)", &self.module));
        self.profile = profile;
        ui
    }

    /// Vad senaste bildrutan kostade, del för del (spelets system i körordning plus motorns
    /// egna steg inom parentes). Tom före första `step`. Mätningen kostar några `Instant::now`.
    pub fn frame_profile(&self) -> &[PhaseTime] {
        &self.profile
    }

    /// Anropar `ymer_ui` med klicken sedan förra bildrutan och byter ut UI-trädet. Ett
    /// ogiltigt träd är ett fel och det förra trädet ligger kvar.
    fn run_ui(&mut self, dt: f32) -> Result<()> {
        let result = self.run_module_ui(dt);
        // E-30: skärmarna (entiteter med `Ui`) ritas även när modulens träd var ogiltigt.
        let mut shared = lock(&self.ui);
        compose_screens(&mut self.world, self.source.as_ref(), &mut shared);
        result
    }

    fn run_module_ui(&mut self, dt: f32) -> Result<()> {
        if !self.module.has_ui() {
            // Klick på `.ui`-skärmar har ingen mottagare; de ska inte samlas på hög.
            let mut ui = lock(&self.ui);
            ui.clicks.clear();
            ui.changes.clear();
            return Ok(());
        }
        let (clicked, changed, viewport) = {
            let mut ui = lock(&self.ui);
            (
                std::mem::take(&mut ui.clicks),
                std::mem::take(&mut ui.changes),
                ui.viewport,
            )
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
        // E-30: trädets toppnoder får ankaret från skärmen de hör till.
        let anchor = module_screen(&mut self.world).unwrap_or_default();
        // P5: har runtimen kvar förra trädet, tolkat med samma ankare, får modulen svara `=`.
        // Tas ur tillståndet, så att ett fel nedan gör att nästa svar måste vara ett helt träd.
        let kept = lock(&self.ui).module_anchor.take() == Some(anchor);
        let mut blob = encode_ui_input(&UiInput {
            viewport,
            scale,
            clicked: &clicked,
            changed: &changed,
        });
        // E-35: med en andra skärm följer dess storlek sist (bit 1); annars är blobben som förut.
        let second = lock(&self.ui).second_viewport;
        let flags = u32::from(kept) | if second.is_some() { 2 } else { 0 };
        blob.extend_from_slice(&flags.to_le_bytes());
        for v in second.into_iter().flatten() {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        let out = self.module.run_ui(dt, &blob).context("ymer_ui")?;
        let nodes = match out {
            None => return Ok(()),
            Some(same) if kept && same == b"=" => {
                lock(&self.ui).module_anchor = Some(anchor);
                return Ok(());
            }
            Some(json) if json.is_empty() => None,
            Some(json) => Some(
                parse_ui_tree_anchored(&json, anchor_of(anchor))
                    .context("ymer_ui lämnade ett ogiltigt UI-träd")?
                    .children,
            ),
        };
        let mut ui = lock(&self.ui);
        ui.module_nodes = nodes;
        ui.module_anchor = Some(anchor);
        ui.composed = None;
        Ok(())
    }

    /// Modulens senaste UI-träd (helskärms-`stack` med modulens toppnoder), om den visar något.
    pub fn ui_document(&self) -> Option<Document> {
        lock(&self.ui).document.clone()
    }

    /// E-35: noderna med `screen: 1`, när en andra skärm är satt och något visas där.
    pub fn ui_document_second(&self) -> Option<Document> {
        lock(&self.ui).second.clone()
    }

    /// Räknas upp när dokumenten byggs om. Samma tal: [`GameRuntime::ui_document`] och
    /// [`GameRuntime::ui_document_second`] ger samma sak som sist, och en värd kan rita om sin
    /// förra lista i stället för att lägga ut trädet igen.
    pub fn ui_revision(&self) -> u64 {
        lock(&self.ui).revision
    }

    /// E-35: enheten har en andra skärm på så här många punkter (`None`: bara en, standard).
    /// Modulen får veta det i `ymer_ui` och toppnoder med `screen: 1` hamnar i
    /// [`GameRuntime::ui_document_second`]. Gäller från nästa `step`.
    pub fn set_second_screen(&mut self, size: Option<[f32; 2]>) {
        let mut ui = lock(&self.ui);
        ui.second_viewport = size;
        ui.composed = None;
    }

    /// Plattformen spelet laddades för.
    pub fn platform(&self) -> Platform {
        self.platform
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

    /// E-13: lägger en ändring av textfältet `id` i kön, som om spelaren skrivit `value` i
    /// det (för headless och tester). Samma id två gånger före nästa `step`: det senaste gäller.
    pub fn queue_ui_change(&mut self, id: impl AsRef<str>, value: impl AsRef<str>) {
        lock(&self.ui).push_change(id.as_ref(), value.as_ref());
    }

    /// E-13: textfältsändringar som väntar på nästa `step`, `(id, värde)`.
    pub fn pending_ui_changes(&self) -> Vec<(String, String)> {
        lock(&self.ui).changes.clone()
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
}

type IdHash = std::hash::BuildHasherDefault<IdHasher>;

/// Hash för entiteter och ABI-id:n: ett heltal som motorn själv delat ut, så std:s skydd mot
/// valda nycklar (SipHash) behövs inte. Varje rad till modulen slås upp här (P5b).
#[derive(Default)]
struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    fn finish(&self) -> u64 {
        // Tabellen väljer plats på de låga bitarna och jämför de höga: blanda ned de höga.
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// Stabila entitets-id:n i ABI:t (rows, kommandon, entitetsfält). Ett id delas ut första
/// gången en entitet når en modul och återanvänds aldrig; 0 är aldrig ett id.
pub(crate) struct AbiIds {
    to_id: HashMap<Entity, u32, IdHash>,
    to_entity: HashMap<u32, Entity, IdHash>,
    /// Nästa id. Delas med värdimporterna: `scene_spawn` (E-10) reserverar id:n i förväg.
    next: Arc<AtomicU32>,
    /// E-1: texturhandtagen, delade med värdimporten `texture_id`.
    textures: SharedTextures,
}

/// E-1: texturnamn och deras handtag i ABI:t. Handtag `n` är `names[n - 1]`; 0 är den vita
/// rutan (tomt namn). Ett namn får sitt handtag första gången det behövs och behåller det.
#[derive(Default)]
pub(crate) struct TextureIds {
    names: Vec<String>,
    by_name: HashMap<String, u32>,
}

type SharedTextures = Arc<Mutex<TextureIds>>;

impl TextureIds {
    fn id_for(&mut self, name: &str) -> u32 {
        if name.is_empty() {
            return 0;
        }
        if let Some(&id) = self.by_name.get(name) {
            return id;
        }
        self.names.push(name.to_string());
        let id = self.names.len() as u32;
        self.by_name.insert(name.to_string(), id);
        id
    }

    /// Namnet för ett handtag från modulen; ett handtag som aldrig delats ut är ett fel.
    fn name_of(&self, id: u32) -> Result<String> {
        if id == 0 {
            return Ok(String::new());
        }
        self.names.get(id as usize - 1).cloned().with_context(|| {
            format!("SpriteTexture: texturhandtaget {id} har aldrig delats ut (texture_id)")
        })
    }
}

fn textures_lock(t: &SharedTextures) -> std::sync::MutexGuard<'_, TextureIds> {
    t.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Vad ett id från modulen pekar på.
pub(crate) enum IdLookup {
    Live(Entity),
    /// Id:t har delats ut men entiteten finns inte längre.
    Gone,
    /// Id:t har aldrig delats ut (eller är 0).
    Unknown,
}

impl Default for AbiIds {
    fn default() -> Self {
        AbiIds {
            to_id: HashMap::default(),
            to_entity: HashMap::default(),
            next: Arc::new(AtomicU32::new(1)),
            textures: SharedTextures::default(),
        }
    }
}

impl AbiIds {
    pub(crate) fn id_of(&mut self, entity: Entity) -> u32 {
        if let Some(&id) = self.to_id.get(&entity) {
            return id;
        }
        let id = reserve_id(&self.next);
        self.to_id.insert(entity, id);
        self.to_entity.insert(id, entity);
        id
    }

    pub(crate) fn lookup(&self, world: &World, id: u32) -> IdLookup {
        match self.to_entity.get(&id) {
            Some(&e) if world.get_entity(e).is_ok() => IdLookup::Live(e),
            _ if id != 0 && id < self.next.load(Ordering::Relaxed) => IdLookup::Gone,
            _ => IdLookup::Unknown,
        }
    }

    /// E-10: knyter ett reserverat id till entiteten (som inte har något id än).
    fn bind(&mut self, id: u32, entity: Entity) {
        self.to_id.insert(entity, id);
        self.to_entity.insert(id, entity);
    }

    /// Glömmer entiteter som inte finns längre (deras id:n förblir förbrukade).
    fn prune(&mut self, world: &World) {
        self.to_id.retain(|e, _| world.get_entity(*e).is_ok());
        let to_id = &self.to_id;
        self.to_entity.retain(|_, e| to_id.contains_key(e));
    }
}

/// Spawnar `scene`; misslyckas det tas det som hann skapas bort igen, så att världen är som förut.
fn spawn_scene_atomic(
    world: &mut World,
    registry: &TypeRegistry,
    scene: &Scene,
) -> Result<std::collections::BTreeMap<u32, Entity>> {
    let before: std::collections::HashSet<Entity> = world.iter_entities().map(|e| e.id()).collect();
    scene.spawn_into(world, registry).inspect_err(|_| {
        let stray: Vec<Entity> = world
            .iter_entities()
            .map(|e| e.id())
            .filter(|e| !before.contains(e))
            .collect();
        for entity in stray {
            let _ = world.try_despawn(entity);
        }
    })
}

/// E-10: instansierar de scener som `scene_spawn` köat, i anropsordning. Scenens rötter hamnar
/// under föräldern och den första roten får det reserverade id:t. En förälder som inte finns
/// längre ger ingenting (som om instansen tagits bort med den).
fn apply_scene_spawns(
    world: &mut World,
    registry: &TypeRegistry,
    ids: &mut AbiIds,
    scenes: &SharedScenes,
) {
    let spawns = std::mem::take(&mut scenes_lock(scenes).spawns);
    for spawn in spawns {
        let parent = match spawn.parent {
            0 => None,
            id => match ids.lookup(world, id) {
                IdLookup::Live(e) => Some(e),
                _ => {
                    runtime_warn(
                        world,
                        format!(
                            "scene_spawn {:?}: the parent {id} is gone, nothing was spawned",
                            spawn.path
                        ),
                    );
                    continue;
                }
            },
        };
        match spawn_scene_atomic(world, registry, &spawn.scene) {
            Ok(mapping) => {
                let roots: Vec<Entity> = spawn
                    .scene
                    .entities
                    .iter()
                    .filter(|e| e.parent.is_none())
                    .map(|e| mapping[&e.id])
                    .collect();
                if let Some(parent) = parent {
                    for &root in &roots {
                        world.entity_mut(root).insert(ChildOf(parent));
                    }
                }
                if let Some(&first) = roots.first() {
                    ids.bind(spawn.id, first);
                }
            }
            Err(err) => runtime_error(world, format!("scene_spawn {:?}: {err:#}", spawn.path)),
        }
    }
}

fn runtime_error(world: &mut World, message: String) {
    log::error!("{message}");
    if let Some(mut console) = world.get_resource_mut::<ConsoleLog>() {
        console.push(LogLevel::Error, message, "runtime");
    }
}

fn runtime_warn(world: &mut World, message: String) {
    log::warn!("{message}");
    if let Some(mut console) = world.get_resource_mut::<ConsoleLog>() {
        console.push(LogLevel::Warn, message, "runtime");
    }
}

/// Nästa entitets-id ur räknaren.
fn reserve_id(next: &AtomicU32) -> u32 {
    let id = next.fetch_add(1, Ordering::Relaxed);
    assert!(id != u32::MAX, "entitets-id:n är slut");
    id
}

/// ABI-id:t för en entitetsreferens: 0 för ingen eller en entitet som inte finns längre.
fn abi_ref(world: &World, ids: &mut AbiIds, entity: Option<Entity>) -> u32 {
    match entity {
        Some(e) if world.get_entity(e).is_ok() => ids.id_of(e),
        _ => 0,
    }
}

/// Ett `entity`-fält från modulen: 0 och en borttagen entitet blir "ingen"; ett id som
/// aldrig delats ut är ett fel.
fn field_ref(world: &World, ids: &AbiIds, id: u32) -> Result<Option<Entity>> {
    if id == 0 {
        return Ok(None);
    }
    match ids.lookup(world, id) {
        IdLookup::Live(e) => Ok(Some(e)),
        IdLookup::Gone => Ok(None),
        IdLookup::Unknown => bail!("entitets-id {id} finns inte (har aldrig delats ut)"),
    }
}

/// `Parent.entity` från modulen: 0 är ingen förälder; föräldern måste finnas.
fn parent_ref(world: &World, ids: &AbiIds, id: u32) -> Result<Option<Entity>> {
    if id == 0 {
        return Ok(None);
    }
    match ids.lookup(world, id) {
        IdLookup::Live(e) => Ok(Some(e)),
        IdLookup::Gone => bail!("Parent: entitet {id} finns inte längre"),
        IdLookup::Unknown => bail!("Parent: entitets-id {id} finns inte (har aldrig delats ut)"),
    }
}

/// Det som är detsamma varje gång ett system körs: frågans kolumner och filter, uppslagna ur
/// modulens beskrivning en gång (P5; se [`QueryCache::prepared`]).
struct Prepared {
    query: QueryDesc,
    columns: Vec<usize>,
    cols: Vec<Column>,
    /// Bit i närvaromasken per kolumn (`optional`), annars `None`.
    bits: Vec<Option<u32>>,
    /// Har kolumnen ett entitetsfält? Då skrivs den alltid tillbaka: det rensar också en
    /// referens till en entitet som inte finns längre.
    refs: Vec<bool>,
    /// Får modulen skriva kolumnen?
    writes: Vec<bool>,
    /// Någon skrivbar kolumn har ett entitetsfält: raderna behandlas även när de är orörda.
    always: bool,
    payload_size: usize,
    /// Frågans plats i [`QueryCache::states`].
    state: usize,
}

/// En förberedd fråga i den här bildrutan: entiteterna som matchar och deras del av bloben.
struct QueryPlan<'a> {
    prep: &'a Prepared,
    /// Närvaromasken som skickades, per rad.
    masks: Vec<u32>,
    handles: Vec<Entity>,
    ids: Vec<u32>,
    /// Frågans del av input- (och output-) blobben.
    range: std::ops::Range<usize>,
}

fn has(e: &EntityRef, c: &Column) -> bool {
    match c {
        Column::Module(name) => e
            .get::<DynamicComponent>()
            .is_some_and(|dc| dc.get(name).is_some()),
        Column::Transform => e.contains::<Transform>(),
        Column::Sprite => e.contains::<Sprite>(),
        Column::Parent => e.contains::<ChildOf>(),
        Column::Camera => e.contains::<Camera>(),
        Column::SpriteTexture => e.contains::<Sprite>(),
        Column::Collider => e.contains::<Collider>(),
        Column::RigidBody => e.contains::<RigidBody>(),
        Column::Ui => e.contains::<Ui>(),
        Column::TileLayer => e.contains::<TileLayer>(),
    }
}

/// Vad en fråga kräver av en entitet.
struct Filter {
    required: Vec<Column>,
    with: Vec<Column>,
    without: Vec<Column>,
    /// Ett system av den gamla formen utan kolumner: entiteter med modulkomponenter.
    legacy_empty: bool,
}

impl Filter {
    /// Filtret som bevy-komponenter: modulkomponenter blir markörer (E-33,
    /// `ymer_scene::markers`), så att samma krav väljer arketyper.
    fn key(&self, world: &mut World) -> FilterKey {
        let mut ids = |cols: &[&Column]| {
            let mut v: Vec<ComponentId> = cols.iter().map(|c| c.component_id(world)).collect();
            v.sort();
            v.dedup();
            v
        };
        let with: Vec<&Column> = self.required.iter().chain(&self.with).collect();
        let without: Vec<&Column> = self.without.iter().collect();
        let base = if !with.is_empty() {
            Base::Any
        } else if self.legacy_empty {
            Base::Dynamic
        } else {
            Base::AbiVisible
        };
        FilterKey {
            with: ids(&with),
            without: ids(&without),
            base,
        }
    }
}

/// Vad en entitet utan krav (inga kolumner, inget `with`) måste ha för att räknas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Base {
    /// Kraven räcker.
    Any,
    /// Det gamla systemet utan kolumner: modulkomponenter (`DynamicComponent`).
    Dynamic,
    /// Något som en modul kan se: modulkomponenter eller en motorkomponent i ABI:t.
    AbiVisible,
}

/// En fråga som bevy-filter: komponenter som krävs, som inte får finnas, och basen.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FilterKey {
    with: Vec<ComponentId>,
    without: Vec<ComponentId>,
    base: Base,
}

/// E-33: en `QueryState` per filter. Bevy håller listan över matchande arketyper och
/// uppdaterar den bara med nya arketyper, så en fråga besöker bara sina träffar. Byggs om
/// om världen byts.
#[derive(Default)]
struct QueryCache {
    world: Option<bevy_ecs::world::WorldId>,
    states: Vec<QueryState<Entity>>,
    /// Filtrets plats i `states`; slås upp när ett system förbereds.
    by_filter: HashMap<FilterKey, usize>,
    /// Förberedda frågor per modul och system. Modulen känns igen på sin beskrivning, som hålls
    /// vid liv här så att adressen inte kan återanvändas.
    prepared: HashMap<(usize, u32), PreparedSystem>,
}

type PreparedSystem = (Arc<ymer_script::Description>, Arc<PreparedQueries>);

struct PreparedQueries {
    queries: Vec<Prepared>,
    /// Frågepar som skriver samma kolumn: `(fråga, fråga, kolumn, namn)`. En entitet får bara
    /// finnas i den ena.
    clashes: Vec<(usize, usize, Column, String)>,
}

impl QueryCache {
    /// Systemets frågor, förberedda första gången. Komponent-id:n hör till världen, så en ny
    /// värld gör om allt.
    fn prepared(
        &mut self,
        world: &mut World,
        desc: &Arc<ymer_script::Description>,
        names: &Names,
        sys: &SystemDesc,
    ) -> Result<Arc<PreparedQueries>> {
        if self.world != Some(world.id()) {
            self.states.clear();
            self.by_filter.clear();
            self.prepared.clear();
            self.world = Some(world.id());
        }
        let key = (Arc::as_ptr(desc) as usize, sys.id);
        if let Some((_, ready)) = self.prepared.get(&key) {
            return Ok(Arc::clone(ready));
        }
        let queries = sys
            .queries()
            .into_iter()
            .map(|query| {
                let (filter, mut prep) = prepare(world, desc, names, sys, query)?;
                prep.state = self.state(world, filter);
                Ok(prep)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut clashes = Vec::new();
        for (i, a) in queries.iter().enumerate() {
            for (j, b) in queries.iter().enumerate().skip(i + 1) {
                for name in &a.query.writes {
                    if b.query.writes.contains(name) {
                        let id = desc.query_component(sys, &a.query, name)?;
                        clashes.push((i, j, Column::of(desc, names, id)?, name.clone()));
                    }
                }
            }
        }
        let ready = Arc::new(PreparedQueries { queries, clashes });
        self.prepared
            .insert(key, (Arc::clone(desc), Arc::clone(&ready)));
        Ok(ready)
    }

    /// Platsen för filtrets fråga, byggd första gången.
    fn state(&mut self, world: &mut World, key: FilterKey) -> usize {
        if let Some(&i) = self.by_filter.get(&key) {
            return i;
        }
        let mut b = QueryBuilder::<Entity>::new(world);
        for &id in &key.with {
            b.with_id(id);
        }
        for &id in &key.without {
            b.without_id(id);
        }
        match key.base {
            Base::Any => {}
            Base::Dynamic => {
                b.with::<DynamicComponent>();
            }
            Base::AbiVisible => {
                b.or(|b| {
                    b.with::<DynamicComponent>();
                    b.with::<Transform>();
                    b.with::<Sprite>();
                    b.with::<ChildOf>();
                    b.with::<Camera>();
                    b.with::<Collider>();
                    b.with::<RigidBody>();
                });
            }
        }
        self.states.push(b.build());
        self.by_filter.insert(key, self.states.len() - 1);
        self.states.len() - 1
    }

    /// Entiteterna som matchar frågan, i `Entity`-ordning (som när hela världen skannades).
    fn matching(&mut self, world: &World, state: usize) -> Vec<Entity> {
        let state = &mut self.states[state];
        state.update_archetypes(world);
        let mut handles: Vec<Entity> = state.iter(world).collect();
        handles.sort_unstable();
        handles
    }
}

fn query_label(q: &QueryDesc) -> String {
    if q.name.is_empty() {
        String::new()
    } else {
        format!(", fråga {:?}", q.name)
    }
}

/// Slår upp en frågas kolumner och filter i modulens beskrivning.
fn prepare(
    world: &mut World,
    desc: &ymer_script::Description,
    names: &Names,
    sys: &SystemDesc,
    query: QueryDesc,
) -> Result<(FilterKey, Prepared)> {
    let columns = desc.query_columns(sys, &query)?;
    let cols: Vec<Column> = columns
        .iter()
        .map(|&id| Column::of(desc, names, id))
        .collect::<Result<_>>()?;
    // Bit i närvaromasken per kolumn (bara `optional`-kolumner har en).
    let bits: Vec<Option<u32>> = columns
        .iter()
        .map(|&id| {
            let name = desc.component(id).map(|c| c.name.as_str()).unwrap_or("");
            query
                .optional
                .iter()
                .position(|o| o == name)
                .map(|b| b as u32)
        })
        .collect();
    let named = |list: &[String]| -> Result<Vec<Column>> {
        list.iter()
            .map(|n| Column::of(desc, names, desc.query_component(sys, &query, n)?))
            .collect()
    };
    let filter = Filter {
        required: columns
            .iter()
            .zip(&bits)
            .filter(|(_, bit)| bit.is_none())
            .map(|(&id, _)| Column::of(desc, names, id))
            .collect::<Result<_>>()?,
        with: named(&query.with)?,
        without: named(&query.without)?,
        legacy_empty: sys.queries.is_none() && columns.is_empty(),
    }
    .key(world);
    let sizes = columns
        .iter()
        .map(|&i| desc.component(i).map_or(0, |c| c.size_bytes()));
    let payload_size = sizes.sum::<usize>() + if query.has_mask() { 4 } else { 0 };
    let refs: Vec<bool> = columns
        .iter()
        .map(|&id| {
            desc.component(id).is_some_and(|c| {
                c.fields
                    .iter()
                    .any(|f| f.ty == ymer_script::FieldType::Entity)
            })
        })
        .collect();
    let writes: Vec<bool> = columns
        .iter()
        .map(|&id| {
            desc.component(id)
                .is_some_and(|c| query.writes.contains(&c.name))
        })
        .collect();
    let always = refs.iter().zip(&writes).any(|(r, w)| *r && *w);
    Ok((
        filter,
        Prepared {
            query,
            columns,
            cols,
            bits,
            refs,
            writes,
            always,
            payload_size,
            state: 0,
        },
    ))
}

/// `every`: ger `dt` att köra systemet med den här bildrutan (summan av de som hoppades över),
/// eller `None` när det ska vänta. System utan `every` körs alltid med bildrutans `dt`.
fn due(
    state: &mut HashMap<(usize, u32), (u32, f32)>,
    owner: usize,
    sys: &SystemDesc,
    dt: f32,
) -> Option<f32> {
    if sys.every <= 1 {
        return Some(dt);
    }
    let (frames, acc) = state.entry((owner, sys.id)).or_insert((sys.every - 1, 0.0));
    *frames += 1;
    *acc += dt;
    if *frames < sys.every {
        return None;
    }
    let total = *acc;
    *frames = 0;
    *acc = 0.0;
    Some(total)
}

fn run_one(
    world: &mut World,
    module: &mut GameModule,
    names: &Names,
    sys: &SystemDesc,
    dt: f32,
    ids: &mut AbiIds,
    queries: &mut QueryCache,
) -> Result<()> {
    // Delad referens: att klona hela beskrivningen kostade över hälften av motorns tid per
    // system (mätt 2026-12-21, `askr_profile`).
    let desc = module.description_arc();

    // Bygg varje fråga: matchande entiteter i Entity-ordning (stabil mellan körningar).
    let prepared = queries.prepared(world, &desc, names, sys)?;
    // En obligatorisk fråga utan rader: hoppa över hela systemet innan något kodas.
    for prep in &prepared.queries {
        if prep.query.required && queries.matching(world, prep.state).is_empty() {
            return Ok(());
        }
    }
    let mut plans = Vec::with_capacity(prepared.queries.len());
    let mut input = Vec::with_capacity(1024);
    for prep in &prepared.queries {
        let Prepared {
            query,
            columns,
            cols,
            bits,
            payload_size,
            ..
        } = prep;
        let payload_size = *payload_size;
        let handles = queries.matching(world, prep.state);
        // Samma format som `RowsBuilder`, skrivet på plats.
        let start = input.len();
        input.extend_from_slice(&(handles.len() as u32).to_le_bytes());
        let mut row_ids = Vec::with_capacity(handles.len());
        let mut masks = Vec::with_capacity(handles.len());
        for &entity in &handles {
            let e = world.entity(entity);
            // Id:t fylls i sist: kolumnernas entitetsfält får sina id:n före raden själv.
            let id_at = input.len();
            input.extend_from_slice(&[0; 4]);
            let payload = &mut input;
            let mut mask = 0u32;
            for (col, bit) in cols.iter().zip(bits) {
                if let Some(bit) = bit
                    && has(&e, col)
                {
                    mask |= 1 << bit;
                }
            }
            if query.has_mask() {
                payload.extend_from_slice(&mask.to_le_bytes());
            }
            for ((col, &id), bit) in cols.iter().zip(columns).zip(bits) {
                if bit.is_some_and(|b| mask & (1 << b) == 0) {
                    let size = desc.component(id).map_or(0, |c| c.size_bytes());
                    payload.resize(payload.len() + size, 0);
                    continue;
                }
                match col {
                    Column::Module(name) => {
                        let comp = desc.component(id).context("komponent saknas")?;
                        let dc = e
                            .get::<DynamicComponent>()
                            .context("entiteten förlorade sina dynamiska komponenter")?;
                        let fields = dc.get(name).context("komponent saknas")?;
                        codec::encode_component_refs(comp, fields, payload, &mut |r| {
                            Ok(abi_ref(world, ids, r))
                        })?;
                    }
                    Column::Parent => {
                        let parent = e.get::<ChildOf>().context("Parent saknas")?.0;
                        let id = abi_ref(world, ids, Some(parent));
                        payload.extend_from_slice(&id.to_le_bytes());
                    }
                    Column::Transform => codec::encode_transform(
                        e.get::<Transform>().context("Transform saknas")?,
                        payload,
                    ),
                    Column::Sprite => {
                        codec::encode_sprite(e.get::<Sprite>().context("Sprite saknas")?, payload)
                    }
                    Column::Camera => {
                        let start = payload.len();
                        codec::encode_camera(e.get::<Camera>().context("Camera saknas")?, payload);
                        // En modul från före E-34 läser 24 byte (`Description::engine_revision`).
                        let size = desc.component(id).map_or(0, |c| c.size_bytes());
                        payload.truncate(start + size);
                    }
                    Column::Collider => codec::encode_collider(
                        e.get::<Collider>().context("Collider saknas")?,
                        payload,
                    ),
                    Column::RigidBody => codec::encode_rigid_body(
                        e.get::<RigidBody>().context("RigidBody saknas")?,
                        payload,
                    ),
                    Column::SpriteTexture => {
                        let name = &e.get::<Sprite>().context("Sprite saknas")?.texture;
                        let id = textures_lock(&ids.textures).id_for(name);
                        payload.extend_from_slice(&id.to_le_bytes());
                    }
                    Column::Ui => {
                        let ui = e.get::<Ui>().context("Ui saknas")?;
                        let id = textures_lock(&ids.textures).id_for(&ui.source);
                        codec::encode_ui(ui, id, payload);
                    }
                    Column::TileLayer => {
                        let mut textures = textures_lock(&ids.textures);
                        codec::encode_tile_layer(
                            e.get::<TileLayer>().context("TileLayer saknas")?,
                            &mut |name| textures.id_for(name),
                            payload,
                        )?;
                    }
                }
            }
            let id = ids.id_of(entity);
            row_ids.push(id);
            masks.push(mask);
            let row = input.len() - id_at - 4;
            ensure!(
                row == payload_size,
                "raden har {row} byte, väntade {payload_size}"
            );
            input[id_at..id_at + 4].copy_from_slice(&id.to_le_bytes());
        }
        plans.push(QueryPlan {
            prep,
            masks,
            handles,
            ids: row_ids,
            range: start..input.len(),
        });
    }

    // En entitet får finnas i högst en fråga som skriver en viss kolumn. En optional-kolumn som
    // entiteten saknar skrivs inte, så den krockar inte.
    for (i, j, col, name) in &prepared.clashes {
        let (a, b) = (&plans[*i], &plans[*j]);
        let clash = a
            .handles
            .iter()
            .position(|e| b.handles.contains(e) && has(&world.entity(*e), col));
        if let Some(pos) = clash {
            bail!(
                "system {:?}: entitet {} finns i frågorna {:?} och {:?}, som båda skriver {name:?}",
                sys.name,
                a.ids[pos],
                a.prep.query.name,
                b.prep.query.name
            );
        }
    }

    let output = module.run_system(sys.id, dt, &input)?;

    // Validera allt innan världen ändras.
    let mut row_updates = Vec::new();
    for plan in &plans {
        let prep = plan.prep;
        // P5b: hela frågan kom tillbaka orörd, det vanliga för de flesta frågor.
        if !prep.always && output.rows[plan.range.clone()] == input[plan.range.clone()] {
            continue;
        }
        let label = query_label(&prep.query);
        let rows = parse_rows(&output.rows[plan.range.clone()], prep.payload_size)
            .with_context(|| format!("output{label}"))?;
        ensure!(
            rows.len() == plan.handles.len(),
            "modulen ändrade antalet rader{label}"
        );
        // P5: det modulen fick. En kolumn som kommer tillbaka orörd behöver varken tolkas eller
        // skrivas; de flesta system skriver få fält per bildruta.
        let sent = parse_rows(&input[plan.range.clone()], prep.payload_size)?;
        for (row, (id, payload)) in rows.iter().enumerate() {
            ensure!(
                *id == plan.ids[row],
                "modulen ändrade entitets-id på rad {row}{label} till {id}"
            );
            if !prep.always && *payload == sent[row].1 {
                continue;
            }
            let entity = plan.handles[row];
            // Masken är bara indata; en saknad optional-kolumn skrivs aldrig tillbaka.
            let mut at = if prep.query.has_mask() { 4 } else { 0 };
            for ((((col, &cid), bit), refs), writes) in prep
                .cols
                .iter()
                .zip(&prep.columns)
                .zip(&prep.bits)
                .zip(&prep.refs)
                .zip(&prep.writes)
            {
                let comp = desc.component(cid).context("komponent saknas")?;
                let size = comp.size_bytes();
                let bytes = &payload[at..at + size];
                let same = !refs && *bytes == sent[row].1[at..at + size];
                at += size;
                if same || !writes || bit.is_some_and(|b| plan.masks[row] & (1 << b) == 0) {
                    continue;
                }
                row_updates.push((
                    entity,
                    match col {
                        Column::Module(name) => RowUpdate::Module(
                            name.clone(),
                            codec::decode_component_refs(comp, bytes, &mut |id| {
                                field_ref(world, ids, id)
                            })?,
                        ),
                        Column::Parent => {
                            let id = u32::from_le_bytes(bytes.try_into().context("Parent")?);
                            RowUpdate::Parent(parent_ref(world, ids, id)?)
                        }
                        Column::Transform => RowUpdate::Transform(codec::decode_transform(bytes)?),
                        Column::Camera => {
                            let base = world.get::<Camera>(entity).copied().unwrap_or_default();
                            RowUpdate::Camera(codec::decode_camera(bytes, &base)?)
                        }
                        Column::Collider => RowUpdate::Collider(codec::decode_collider(bytes)?),
                        Column::RigidBody => RowUpdate::RigidBody(codec::decode_rigid_body(bytes)?),
                        Column::Ui => RowUpdate::Ui(decode_ui(ids, bytes)?),
                        Column::TileLayer => RowUpdate::TileLayer(decode_tiles(ids, bytes)?),
                        Column::SpriteTexture => {
                            let id = u32::from_le_bytes(bytes.try_into().context("SpriteTexture")?);
                            RowUpdate::SpriteTexture(textures_lock(&ids.textures).name_of(id)?)
                        }
                        // Texturen följer med: den finns inte i ABI:t, så den läses från entiteten.
                        Column::Sprite => {
                            let texture = world
                                .get::<Sprite>(entity)
                                .map(|s| s.texture.clone())
                                .unwrap_or_default();
                            RowUpdate::Sprite(codec::decode_sprite(bytes, &texture)?)
                        }
                    },
                ));
            }
        }
    }
    let mut despawns = Vec::new();
    let mut spawns = Vec::new();
    for command in &output.commands {
        match command {
            Command::Despawn { entity } => match ids.lookup(world, *entity) {
                IdLookup::Live(e) => despawns.push(e),
                // Redan borta (t.ex. med sin förälder): inget att göra.
                IdLookup::Gone => {}
                IdLookup::Unknown => bail!(
                    "modulen försökte ta bort entitet {entity}, som inte finns (id:t har aldrig delats ut)"
                ),
            },
            Command::Spawn { token, components } => {
                let mut spawn = Spawn {
                    token: *token,
                    ..Default::default()
                };
                for (index, bytes) in components {
                    let comp = desc
                        .component(*index as usize)
                        .with_context(|| format!("spawn nämner okänt komponentindex {index}"))?;
                    if index & ENGINE_COMPONENT_FLAG != 0 {
                        match Column::of(&desc, names, *index as usize)? {
                            Column::Transform => {
                                spawn.transform = Some(codec::decode_transform(bytes)?)
                            }
                            Column::Sprite => spawn.sprite = Some(codec::decode_sprite(bytes, "")?),
                            Column::Camera => {
                                spawn.camera =
                                    Some(codec::decode_camera(bytes, &Camera::default())?)
                            }
                            Column::Collider => {
                                spawn.collider = Some(codec::decode_collider(bytes)?)
                            }
                            Column::RigidBody => {
                                spawn.body = Some(codec::decode_rigid_body(bytes)?)
                            }
                            Column::Ui => spawn.ui = Some(decode_ui(ids, bytes)?),
                            Column::TileLayer => spawn.tiles = Some(decode_tiles(ids, bytes)?),
                            Column::SpriteTexture => {
                                let id = u32::from_le_bytes(
                                    bytes.as_slice().try_into().context("SpriteTexture")?,
                                );
                                spawn.texture = Some(textures_lock(&ids.textures).name_of(id)?);
                            }
                            Column::Parent => {
                                let id = u32::from_le_bytes(
                                    bytes.as_slice().try_into().context("Parent")?,
                                );
                                spawn.parent = parent_ref(world, ids, id)?;
                            }
                            Column::Module(_) => {
                                unreachable!("motorindex ger aldrig en modulkolumn")
                            }
                        }
                    } else {
                        spawn.dynamic.insert(
                            &names.0[*index as usize],
                            codec::decode_component_refs(comp, bytes, &mut |id| {
                                field_ref(world, ids, id)
                            })?,
                        );
                        spawn.has_dynamic = true;
                    }
                }
                if let Some(texture) = spawn.texture.take() {
                    let sprite = spawn.sprite.as_mut().context(
                        "spawn med SpriteTexture saknar Sprite (texturen hör till en sprite)",
                    )?;
                    sprite.texture = texture;
                }
                spawns.push(spawn);
            }
        }
    }

    // Föräldrabyten får inte ge en cykel, inte ens tillsammans.
    let mut moved: HashMap<Entity, Option<Entity>> = HashMap::new();
    for (entity, update) in &row_updates {
        if let RowUpdate::Parent(parent) = update {
            moved.insert(*entity, *parent);
            let parent_of = |e: Entity| match moved.get(&e) {
                Some(p) => *p,
                None => world.get::<ChildOf>(e).map(|c| c.0),
            };
            let mut cursor = *parent;
            let mut steps = 0usize;
            while let Some(p) = cursor {
                ensure!(
                    p != *entity,
                    "system {:?}: Parent för entitet {} skulle ge en cykel (en entitet kan inte ligga under sig själv)",
                    sys.name,
                    ids.id_of(*entity)
                );
                steps += 1;
                ensure!(steps < 1_000_000, "Parent-kedjan är för lång");
                cursor = parent_of(p);
            }
        }
    }

    // Tillämpa: rader, sedan kommandon (spawn före despawn, så att ett barn som spawnas
    // under en förälder som tas bort i samma system följer med den).
    for (entity, update) in row_updates {
        match update {
            RowUpdate::Module(name, fields) => {
                if let Some(mut dc) = world.get_mut::<DynamicComponent>(entity)
                    && let Some(slot) = dc.get_mut(&name)
                {
                    *slot = fields;
                }
            }
            RowUpdate::Transform(new) => {
                if let Some(mut t) = world.get_mut::<Transform>(entity)
                    && *t != new
                {
                    *t = new;
                }
            }
            RowUpdate::Sprite(mut new) => {
                if let Some(mut s) = world.get_mut::<Sprite>(entity) {
                    // Texturen är inte en del av Sprite-kolumnen; en SpriteTexture-skrivning
                    // i samma system ska vinna oavsett kolumnordning.
                    new.texture = s.texture.clone();
                    if *s != new {
                        *s = new;
                    }
                }
            }
            RowUpdate::SpriteTexture(name) => {
                if let Some(mut s) = world.get_mut::<Sprite>(entity)
                    && s.texture != name
                {
                    s.texture = name;
                }
            }
            RowUpdate::Camera(new) => {
                if let Some(mut c) = world.get_mut::<Camera>(entity) {
                    *c = new;
                }
            }
            RowUpdate::Collider(new) => {
                if let Some(mut c) = world.get_mut::<Collider>(entity)
                    && *c != new
                {
                    *c = new;
                }
            }
            RowUpdate::RigidBody(new) => {
                if let Some(mut b) = world.get_mut::<RigidBody>(entity)
                    && *b != new
                {
                    *b = new;
                }
            }
            RowUpdate::Ui(new) => {
                if let Some(mut u) = world.get_mut::<Ui>(entity)
                    && *u != new
                {
                    *u = new;
                }
            }
            RowUpdate::TileLayer(new) => {
                if let Some(mut t) = world.get_mut::<TileLayer>(entity)
                    && *t != new
                {
                    *t = new;
                }
            }
            RowUpdate::Parent(new) => {
                let current = world.get::<ChildOf>(entity).map(|c| c.0);
                if current != new {
                    let mut e = world.entity_mut(entity);
                    match new {
                        Some(p) => {
                            e.insert(ChildOf(p));
                        }
                        None => {
                            e.remove::<ChildOf>();
                        }
                    }
                }
            }
        }
    }
    let mut tokens = Vec::new();
    for spawn in spawns {
        let mut entity = world.spawn_empty();
        if let Some(token) = spawn.token {
            tokens.push((token, entity.id()));
        }
        // En spawn utan några komponenter ger som förut en tom DynamicComponent.
        if spawn.has_dynamic
            || (spawn.transform.is_none()
                && spawn.sprite.is_none()
                && spawn.parent.is_none()
                && spawn.camera.is_none()
                && spawn.collider.is_none()
                && spawn.body.is_none()
                && spawn.ui.is_none()
                && spawn.tiles.is_none())
        {
            entity.insert(spawn.dynamic);
        }
        if let Some(t) = spawn.transform {
            // Som vid scenladdning: GlobalTransform räknas ut av propagate_transforms.
            entity.insert((t, GlobalTransform::default()));
        }
        if let Some(s) = spawn.sprite {
            entity.insert(s);
        }
        if let Some(p) = spawn.parent {
            entity.insert(ChildOf(p));
        }
        if let Some(c) = spawn.camera {
            entity.insert(c);
        }
        if let Some(c) = spawn.collider {
            entity.insert(c);
        }
        if let Some(b) = spawn.body {
            entity.insert(b);
        }
        if let Some(u) = spawn.ui {
            entity.insert(u);
        }
        if let Some(t) = spawn.tiles {
            entity.insert(t);
        }
    }
    // Despawn tar barnen med sig (bevys ChildOf/Children).
    for e in despawns {
        if let Ok(entity) = world.get_entity_mut(e) {
            entity.despawn();
        }
    }
    // E-8: modulen får veta vilket id varje token fick, innan nästa system körs.
    for (token, entity) in tokens {
        let id = ids.id_of(entity);
        module
            .notify_spawned(token, id)
            .with_context(|| format!("ymer_spawned({token}, {id})"))?;
    }
    Ok(())
}

/// E-30: en `Ui`-kolumn eller -spawn; källans handtag blir filens namn.
fn decode_ui(ids: &AbiIds, bytes: &[u8]) -> Result<Ui> {
    let source = textures_lock(&ids.textures)
        .name_of(codec::ui_source(bytes))
        .context("Ui.source")?;
    codec::decode_ui(bytes, source)
}

/// E-16: en `TileLayer`-kolumn eller -spawn; bildernas handtag blir namn.
fn decode_tiles(ids: &AbiIds, bytes: &[u8]) -> Result<TileLayer> {
    let textures = textures_lock(&ids.textures);
    codec::decode_tile_layer(bytes, &|id| {
        textures.name_of(id).context("TileLayer.textures")
    })
}

fn drain_logs(world: &mut World, module: &mut GameModule, source: &str) {
    let logs = module.take_logs();
    if logs.is_empty() {
        return;
    }
    let mut console = world.resource_mut::<ConsoleLog>();
    for log in logs {
        let level = match log.level {
            0 => LogLevel::Error,
            1 => LogLevel::Warn,
            2 => LogLevel::Info,
            _ => LogLevel::Log,
        };
        console.push(level, log.text, source);
    }
}

#[cfg(test)]
mod every_tests {
    use super::*;

    fn sys(id: u32, every: u32) -> SystemDesc {
        let json = format!(r#"{{"id":{id},"name":"s","every":{every}}}"#);
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn a_system_without_every_runs_each_frame_with_its_own_dt() {
        let mut st = HashMap::new();
        let s = sys(1, 1);
        assert_eq!(due(&mut st, 0, &s, 0.03), Some(0.03));
        assert_eq!(due(&mut st, 0, &s, 0.05), Some(0.05));
    }

    #[test]
    fn every_three_runs_on_the_third_frame_with_the_summed_dt() {
        let mut st = HashMap::new();
        let s = sys(1, 3);
        assert_eq!(due(&mut st, 0, &s, 0.25), Some(0.25), "första bildrutan körs");
        assert_eq!(due(&mut st, 0, &s, 0.25), None);
        assert_eq!(due(&mut st, 0, &s, 0.25), None);
        assert_eq!(due(&mut st, 0, &s, 0.25), Some(0.75));
        assert_eq!(due(&mut st, 0, &s, 0.5), None, "räknaren börjar om");
    }

    #[test]
    fn systems_and_owners_count_separately() {
        let mut st = HashMap::new();
        let (a, b) = (sys(1, 2), sys(2, 2));
        assert_eq!(due(&mut st, 0, &a, 1.0), Some(1.0));
        assert_eq!(due(&mut st, 0, &b, 1.0), Some(1.0));
        assert_eq!(due(&mut st, 1, &a, 1.0), Some(1.0), "modmodulens egen räknare");
        assert_eq!(due(&mut st, 0, &a, 1.0), None);
        assert_eq!(due(&mut st, 0, &a, 1.0), Some(2.0));
    }
}
