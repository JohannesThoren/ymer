//! Inspelning och uppspelning av en moduls samtal med värden.
//!
//! En inspelning ([`GameModule::start_trace`]) sparar varje anrop in i modulen (system, UI,
//! `ymer_spawned`) med indata och utdata, och varje svar som värden ger modulens importer
//! (`HostApi`), i den ordning de sker. Uppspelningen ([`replay`]) laddar samma modul på nytt,
//! gör samma anrop och svarar importerna ur inspelningen, utan värld, ECS eller fönster, och
//! kräver att modulen ger byte för byte samma utdata.
//!
//! Två användningar: (1) en plattform som ännu inte har hela `GameRuntime` (3DS) kan mäta vad
//! modulens del av en bildruta kostar på riktig hårdvara, och (2) ett motorbyte kan kontrolleras
//! anrop för anrop (wasmtime spelar in, wasmi spelar upp).
//!
//! Formatet är internt och versionerat (`MAGIC`); det är inget utbytesformat.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};

use crate::host::{HostApi, HttpCall, RayHit, ScenePath, StorageFault};
use crate::module::GameModule;

const MAGIC: &[u8; 8] = b"YMTRACE1";

// Poster i strömmen.
const R_HOST: u8 = 0x01;
const R_FRAME: u8 = 0x10;
const R_SYSTEM: u8 = 0x11;
const R_UI: u8 = 0x13;
const R_SPAWNED: u8 = 0x15;
const R_RESULT: u8 = 0x20;

/// Inspelningen medan den pågår; delas mellan modulen och dess värd.
#[derive(Default)]
pub(crate) struct TraceWriter {
    buf: Vec<u8>,
}

pub(crate) type SharedTrace = Arc<Mutex<TraceWriter>>;

pub(crate) fn new_trace() -> SharedTrace {
    let mut w = TraceWriter::default();
    w.buf.extend_from_slice(MAGIC);
    Arc::new(Mutex::new(w))
}

fn lock(t: &SharedTrace) -> std::sync::MutexGuard<'_, TraceWriter> {
    t.lock().unwrap_or_else(|p| p.into_inner())
}

impl TraceWriter {
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.buf.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    pub(crate) fn frame(&mut self, frame: u32, entities: u32) {
        self.u8(R_FRAME);
        self.u32(frame);
        self.u32(entities);
    }
    pub(crate) fn system(&mut self, id: u32, dt: f32, rows: &[u8]) {
        self.u8(R_SYSTEM);
        self.u32(id);
        self.f32(dt);
        self.bytes(rows);
    }
    pub(crate) fn ui(&mut self, dt: f32, input: &[u8]) {
        self.u8(R_UI);
        self.f32(dt);
        self.bytes(input);
    }
    pub(crate) fn spawned(&mut self, token: u32, entity: u32) {
        self.u8(R_SPAWNED);
        self.u32(token);
        self.u32(entity);
    }
    /// Utdata från anropet: `None` om anropet misslyckades.
    pub(crate) fn result(&mut self, out: Option<&[u8]>) {
        self.u8(R_RESULT);
        match out {
            Some(b) => {
                self.u8(1);
                self.bytes(b);
            }
            None => self.u8(0),
        }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

pub(crate) fn finish(t: SharedTrace) -> Vec<u8> {
    match Arc::try_unwrap(t) {
        Ok(m) => m
            .into_inner()
            .unwrap_or_else(|p| p.into_inner())
            .into_bytes(),
        Err(shared) => std::mem::take(&mut lock(&shared).buf),
    }
}

// ------------------------------------------------------------------ värdsvar

/// Importernas nummer i strömmen. Ordningen är formatet; lägg bara till på slutet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum H {
    TimeSeconds,
    DeltaSeconds,
    RandomU32,
    KeyDown,
    KeyPressed,
    MousePosition,
    MouseDown,
    MousePressed,
    MouseWheel,
    UiHasPointer,
    ScreenToWorld,
    TextInput,
    SceneLoad,
    SceneSave,
    SceneSpawn,
    SceneCurrent,
    StorageRead,
    StorageWrite,
    StorageRemove,
    TextureId,
    AssetRead,
    AssetExists,
    AssetList,
    LaunchArg,
    UnixSeconds,
    Platform,
    NetConnect,
    NetState,
    NetSend,
    NetPeek,
    NetPop,
    NetClose,
    HttpStart,
    HttpPeek,
    HttpTake,
    HttpCancel,
    ColliderCount,
    OverlapAabb,
    Raycast,
    MoveAabb,
    ModsList,
    ModsDigest,
    ModsSetEnabled,
}

/// Alla importer i strömmens ordning (för namnen i [`ReplaySummary::host_calls`]).
const ALL_H: [H; 43] = [
    H::TimeSeconds,
    H::DeltaSeconds,
    H::RandomU32,
    H::KeyDown,
    H::KeyPressed,
    H::MousePosition,
    H::MouseDown,
    H::MousePressed,
    H::MouseWheel,
    H::UiHasPointer,
    H::ScreenToWorld,
    H::TextInput,
    H::SceneLoad,
    H::SceneSave,
    H::SceneSpawn,
    H::SceneCurrent,
    H::StorageRead,
    H::StorageWrite,
    H::StorageRemove,
    H::TextureId,
    H::AssetRead,
    H::AssetExists,
    H::AssetList,
    H::LaunchArg,
    H::UnixSeconds,
    H::Platform,
    H::NetConnect,
    H::NetState,
    H::NetSend,
    H::NetPeek,
    H::NetPop,
    H::NetClose,
    H::HttpStart,
    H::HttpPeek,
    H::HttpTake,
    H::HttpCancel,
    H::ColliderCount,
    H::OverlapAabb,
    H::Raycast,
    H::MoveAabb,
    H::ModsList,
    H::ModsDigest,
    H::ModsSetEnabled,
];

fn fault_code(f: StorageFault) -> u8 {
    match f {
        StorageFault::InvalidKey => 1,
        StorageFault::ValueTooLarge => 2,
        StorageFault::QuotaExceeded => 3,
        StorageFault::Io => 4,
    }
}

fn fault_of(code: u8) -> StorageFault {
    match code {
        1 => StorageFault::InvalidKey,
        2 => StorageFault::ValueTooLarge,
        3 => StorageFault::QuotaExceeded,
        _ => StorageFault::Io,
    }
}

/// Värden under inspelning: frågar den riktiga värden och skriver ned svaret.
pub(crate) struct RecordingHost {
    pub(crate) inner: Box<dyn HostApi>,
    pub(crate) trace: SharedTrace,
}

impl RecordingHost {
    fn rec(&self, h: H, write: impl FnOnce(&mut TraceWriter)) {
        let mut t = lock(&self.trace);
        t.u8(R_HOST);
        t.u8(h as u8);
        write(&mut t);
    }
}

fn opt_bytes(t: &mut TraceWriter, v: Option<&[u8]>) {
    match v {
        Some(b) => {
            t.u8(1);
            t.bytes(b);
        }
        None => t.u8(0),
    }
}

fn peek(t: &mut TraceWriter, v: &Result<Option<usize>, i32>) {
    match v {
        Ok(Some(n)) => {
            t.u8(1);
            t.u64(*n as u64);
        }
        Ok(None) => t.u8(0),
        Err(code) => {
            t.u8(2);
            t.u32(*code as u32);
        }
    }
}

impl HostApi for RecordingHost {
    fn time_seconds(&self) -> f64 {
        let v = self.inner.time_seconds();
        self.rec(H::TimeSeconds, |t| t.f64(v));
        v
    }
    fn delta_seconds(&self) -> f32 {
        let v = self.inner.delta_seconds();
        self.rec(H::DeltaSeconds, |t| t.f32(v));
        v
    }
    fn random_u32(&mut self) -> u32 {
        let v = self.inner.random_u32();
        self.rec(H::RandomU32, |t| t.u32(v));
        v
    }
    fn key_down(&self, code: u32) -> bool {
        let v = self.inner.key_down(code);
        self.rec(H::KeyDown, |t| t.bool(v));
        v
    }
    fn key_pressed(&self, code: u32) -> bool {
        let v = self.inner.key_pressed(code);
        self.rec(H::KeyPressed, |t| t.bool(v));
        v
    }
    fn mouse_position(&self) -> [f32; 2] {
        let v = self.inner.mouse_position();
        self.rec(H::MousePosition, |t| {
            t.f32(v[0]);
            t.f32(v[1]);
        });
        v
    }
    fn mouse_down(&self, button: u32) -> bool {
        let v = self.inner.mouse_down(button);
        self.rec(H::MouseDown, |t| t.bool(v));
        v
    }
    fn mouse_pressed(&self, button: u32) -> bool {
        let v = self.inner.mouse_pressed(button);
        self.rec(H::MousePressed, |t| t.bool(v));
        v
    }
    fn mouse_wheel(&self) -> [f32; 2] {
        let v = self.inner.mouse_wheel();
        self.rec(H::MouseWheel, |t| {
            t.f32(v[0]);
            t.f32(v[1]);
        });
        v
    }
    fn ui_has_pointer(&self) -> bool {
        let v = self.inner.ui_has_pointer();
        self.rec(H::UiHasPointer, |t| t.bool(v));
        v
    }
    fn screen_to_world(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let v = self.inner.screen_to_world(x, y);
        self.rec(H::ScreenToWorld, |t| match v {
            Some(p) => {
                t.u8(1);
                p.iter().for_each(|c| t.f32(*c));
            }
            None => t.u8(0),
        });
        v
    }
    fn text_input(&self) -> String {
        let v = self.inner.text_input();
        self.rec(H::TextInput, |t| t.str(&v));
        v
    }
    fn scene_load(&mut self, path: &ScenePath) -> i32 {
        let v = self.inner.scene_load(path);
        self.rec(H::SceneLoad, |t| t.u32(v as u32));
        v
    }
    fn scene_save(&mut self, path: &ScenePath) -> i32 {
        let v = self.inner.scene_save(path);
        self.rec(H::SceneSave, |t| t.u32(v as u32));
        v
    }
    fn scene_spawn(&mut self, path: &ScenePath, parent: u32) -> u32 {
        let v = self.inner.scene_spawn(path, parent);
        self.rec(H::SceneSpawn, |t| t.u32(v));
        v
    }
    fn scene_current(&self) -> String {
        let v = self.inner.scene_current();
        self.rec(H::SceneCurrent, |t| t.str(&v));
        v
    }
    fn storage_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageFault> {
        let v = self.inner.storage_read(key);
        self.rec(H::StorageRead, |t| match &v {
            Ok(Some(b)) => {
                t.u8(1);
                t.bytes(b);
            }
            Ok(None) => t.u8(0),
            Err(f) => {
                t.u8(2);
                t.u8(fault_code(*f));
            }
        });
        v
    }
    fn storage_write(&mut self, key: &str, value: &[u8]) -> Result<(), StorageFault> {
        let v = self.inner.storage_write(key, value);
        self.rec(H::StorageWrite, |t| match v {
            Ok(()) => t.u8(0),
            Err(f) => t.u8(fault_code(f)),
        });
        v
    }
    fn storage_remove(&mut self, key: &str) -> Result<bool, StorageFault> {
        let v = self.inner.storage_remove(key);
        self.rec(H::StorageRemove, |t| match v {
            Ok(b) => {
                t.u8(0);
                t.bool(b);
            }
            Err(f) => t.u8(fault_code(f)),
        });
        v
    }
    fn texture_id(&mut self, name: &str) -> u32 {
        let v = self.inner.texture_id(name);
        self.rec(H::TextureId, |t| t.u32(v));
        v
    }
    fn asset_read(&self, path: &str) -> Option<Vec<u8>> {
        let v = self.inner.asset_read(path);
        self.rec(H::AssetRead, |t| opt_bytes(t, v.as_deref()));
        v
    }
    fn asset_exists(&self, path: &str) -> bool {
        let v = self.inner.asset_exists(path);
        self.rec(H::AssetExists, |t| t.bool(v));
        v
    }
    fn asset_list(&self, prefix: &str) -> Vec<String> {
        let v = self.inner.asset_list(prefix);
        self.rec(H::AssetList, |t| {
            t.u32(v.len() as u32);
            v.iter().for_each(|s| t.str(s));
        });
        v
    }
    fn launch_arg(&self, key: &str) -> Option<String> {
        let v = self.inner.launch_arg(key);
        self.rec(H::LaunchArg, |t| {
            opt_bytes(t, v.as_deref().map(str::as_bytes))
        });
        v
    }
    fn unix_seconds(&self) -> u64 {
        let v = self.inner.unix_seconds();
        self.rec(H::UnixSeconds, |t| t.u64(v));
        v
    }
    fn audio_play(&mut self, channel: u32, name: &str, volume_pct: u32, looping: bool) {
        self.inner.audio_play(channel, name, volume_pct, looping);
    }
    fn audio_stop(&mut self, channel: u32) {
        self.inner.audio_stop(channel);
    }
    fn platform(&self) -> u32 {
        let v = self.inner.platform();
        self.rec(H::Platform, |t| t.u32(v));
        v
    }
    fn net_connect(&mut self, url: &str) -> u32 {
        let v = self.inner.net_connect(url);
        self.rec(H::NetConnect, |t| t.u32(v));
        v
    }
    fn net_state(&mut self, handle: u32) -> u32 {
        let v = self.inner.net_state(handle);
        self.rec(H::NetState, |t| t.u32(v));
        v
    }
    fn net_send(&mut self, handle: u32, frame: &[u8]) -> i32 {
        let v = self.inner.net_send(handle, frame);
        self.rec(H::NetSend, |t| t.u32(v as u32));
        v
    }
    fn net_peek(&mut self, handle: u32) -> Result<Option<usize>, i32> {
        let v = self.inner.net_peek(handle);
        self.rec(H::NetPeek, |t| peek(t, &v));
        v
    }
    fn net_pop(&mut self, handle: u32) -> Option<Vec<u8>> {
        let v = self.inner.net_pop(handle);
        self.rec(H::NetPop, |t| opt_bytes(t, v.as_deref()));
        v
    }
    fn net_close(&mut self, handle: u32) {
        self.inner.net_close(handle);
        self.rec(H::NetClose, |_| {});
    }
    fn http_start(&mut self, call: HttpCall) -> u32 {
        let v = self.inner.http_start(call);
        self.rec(H::HttpStart, |t| t.u32(v));
        v
    }
    fn http_peek(&mut self, id: u32) -> Result<Option<usize>, i32> {
        let v = self.inner.http_peek(id);
        self.rec(H::HttpPeek, |t| peek(t, &v));
        v
    }
    fn http_take(&mut self, id: u32) -> Option<Vec<u8>> {
        let v = self.inner.http_take(id);
        self.rec(H::HttpTake, |t| opt_bytes(t, v.as_deref()));
        v
    }
    fn http_cancel(&mut self, id: u32) {
        self.inner.http_cancel(id);
        self.rec(H::HttpCancel, |_| {});
    }
    fn collider_count(&self) -> usize {
        let v = self.inner.collider_count();
        self.rec(H::ColliderCount, |t| t.u64(v as u64));
        v
    }
    fn overlap_aabb(&self, center: [f32; 2], half: [f32; 2]) -> Vec<u32> {
        let v = self.inner.overlap_aabb(center, half);
        self.rec(H::OverlapAabb, |t| {
            t.u32(v.len() as u32);
            v.iter().for_each(|id| t.u32(*id));
        });
        v
    }
    fn raycast(&self, origin: [f32; 2], dir: [f32; 2], max: f32) -> Option<RayHit> {
        let v = self.inner.raycast(origin, dir, max);
        self.rec(H::Raycast, |t| match v {
            Some(hit) => {
                t.u8(1);
                t.u32(hit.entity);
                t.f32(hit.distance);
                hit.point.iter().for_each(|c| t.f32(*c));
                hit.normal.iter().for_each(|c| t.f32(*c));
            }
            None => t.u8(0),
        });
        v
    }
    fn move_aabb(&self, center: [f32; 2], half: [f32; 2], delta: [f32; 2]) -> ([f32; 2], u32) {
        let v = self.inner.move_aabb(center, half, delta);
        self.rec(H::MoveAabb, |t| {
            t.f32(v.0[0]);
            t.f32(v.0[1]);
            t.u32(v.1);
        });
        v
    }
    fn mods_list(&self) -> String {
        let v = self.inner.mods_list();
        self.rec(H::ModsList, |t| t.str(&v));
        v
    }
    fn mods_digest(&self) -> (u32, [u8; 32]) {
        let v = self.inner.mods_digest();
        self.rec(H::ModsDigest, |t| {
            t.u32(v.0);
            t.buf.extend_from_slice(&v.1);
        });
        v
    }
    fn mods_set_enabled(&mut self, id: &str, on: bool) -> i32 {
        let v = self.inner.mods_set_enabled(id, on);
        self.rec(H::ModsSetEnabled, |t| t.u32(v as u32));
        v
    }
}

// ------------------------------------------------------------------- läsare

struct Cursor {
    /// Inspelningen, utan kopia (den kan vara flera MB på en konsol med 64 MB).
    data: Arc<Vec<u8>>,
    pos: usize,
    /// Första avvikelsen: modulen frågade något annat än inspelningen.
    diverged: Option<String>,
    /// Värdsvar per import (index = importens nummer).
    host_counts: [u64; 64],
}

impl Cursor {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
    fn f64(&mut self) -> Option<f64> {
        self.u64().map(f64::from_bits)
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        self.take(n).map(<[u8]>::to_vec)
    }
    fn str(&mut self) -> Option<String> {
        self.bytes().and_then(|b| String::from_utf8(b).ok())
    }
    fn bool(&mut self) -> Option<bool> {
        self.u8().map(|b| b != 0)
    }
    fn opt_bytes(&mut self) -> Option<Option<Vec<u8>>> {
        match self.u8()? {
            0 => Some(None),
            _ => self.bytes().map(Some),
        }
    }
    fn peek(&mut self) -> Option<Result<Option<usize>, i32>> {
        match self.u8()? {
            0 => Some(Ok(None)),
            1 => self.u64().map(|n| Ok(Some(n as usize))),
            _ => self.u32().map(|c| Err(c as i32)),
        }
    }

    fn diverge(&mut self, why: String) {
        if self.diverged.is_none() {
            self.diverged = Some(why);
        }
    }
}

type SharedCursor = Arc<Mutex<Cursor>>;

fn lock_cursor(c: &SharedCursor) -> std::sync::MutexGuard<'_, Cursor> {
    c.lock().unwrap_or_else(|p| p.into_inner())
}

/// Värden under uppspelning: svarar ur inspelningen. Frågar modulen något annat än det som
/// spelades in noteras avvikelsen (se [`ReplaySummary`]) och importen får ett neutralt svar.
struct ReplayHost {
    cursor: SharedCursor,
}

impl ReplayHost {
    /// Nästa värdsvar, som måste gälla importen `h`; `read` avkodar det.
    fn next<T>(&self, h: H, read: impl FnOnce(&mut Cursor) -> Option<T>) -> Option<T> {
        let mut c = self.cursor.lock().unwrap_or_else(|p| p.into_inner());
        if c.diverged.is_some() {
            return None;
        }
        let at = c.pos;
        match (c.u8(), c.u8()) {
            (Some(R_HOST), Some(tag)) if tag == h as u8 => {
                c.host_counts[usize::from(tag) % 64] += 1;
                let value = read(&mut c);
                if value.is_none() {
                    c.diverge(format!("värdsvaret {h:?} vid {at} är trasigt"));
                }
                value
            }
            (kind, tag) => {
                c.pos = at;
                c.diverge(format!(
                    "modulen anropade {h:?} vid byte {at}, inspelningen har post {kind:?}/{tag:?}"
                ));
                None
            }
        }
    }
}

impl HostApi for ReplayHost {
    fn time_seconds(&self) -> f64 {
        self.next(H::TimeSeconds, Cursor::f64).unwrap_or(0.0)
    }
    fn delta_seconds(&self) -> f32 {
        self.next(H::DeltaSeconds, Cursor::f32).unwrap_or(0.0)
    }
    fn random_u32(&mut self) -> u32 {
        self.next(H::RandomU32, Cursor::u32).unwrap_or(0)
    }
    fn key_down(&self, _: u32) -> bool {
        self.next(H::KeyDown, Cursor::bool).unwrap_or(false)
    }
    fn key_pressed(&self, _: u32) -> bool {
        self.next(H::KeyPressed, Cursor::bool).unwrap_or(false)
    }
    fn mouse_position(&self) -> [f32; 2] {
        self.next(H::MousePosition, |c| Some([c.f32()?, c.f32()?]))
            .unwrap_or_default()
    }
    fn mouse_down(&self, _: u32) -> bool {
        self.next(H::MouseDown, Cursor::bool).unwrap_or(false)
    }
    fn mouse_pressed(&self, _: u32) -> bool {
        self.next(H::MousePressed, Cursor::bool).unwrap_or(false)
    }
    fn mouse_wheel(&self) -> [f32; 2] {
        self.next(H::MouseWheel, |c| Some([c.f32()?, c.f32()?]))
            .unwrap_or_default()
    }
    fn ui_has_pointer(&self) -> bool {
        self.next(H::UiHasPointer, Cursor::bool).unwrap_or(false)
    }
    fn screen_to_world(&self, _: f32, _: f32) -> Option<[f32; 3]> {
        self.next(H::ScreenToWorld, |c| match c.u8()? {
            0 => Some(None),
            _ => Some(Some([c.f32()?, c.f32()?, c.f32()?])),
        })
        .flatten()
    }
    fn text_input(&self) -> String {
        self.next(H::TextInput, Cursor::str).unwrap_or_default()
    }
    fn scene_load(&mut self, _: &ScenePath) -> i32 {
        self.next(H::SceneLoad, Cursor::u32)
            .map_or(-6, |v| v as i32)
    }
    fn scene_save(&mut self, _: &ScenePath) -> i32 {
        self.next(H::SceneSave, Cursor::u32)
            .map_or(-6, |v| v as i32)
    }
    fn scene_spawn(&mut self, _: &ScenePath, _: u32) -> u32 {
        self.next(H::SceneSpawn, Cursor::u32).unwrap_or(0)
    }
    fn scene_current(&self) -> String {
        self.next(H::SceneCurrent, Cursor::str).unwrap_or_default()
    }
    fn storage_read(&self, _: &str) -> Result<Option<Vec<u8>>, StorageFault> {
        self.next(H::StorageRead, |c| match c.u8()? {
            0 => Some(Ok(None)),
            1 => c.bytes().map(|b| Ok(Some(b))),
            _ => c.u8().map(|f| Err(fault_of(f))),
        })
        .unwrap_or(Err(StorageFault::Io))
    }
    fn storage_write(&mut self, _: &str, _: &[u8]) -> Result<(), StorageFault> {
        self.next(H::StorageWrite, |c| {
            c.u8()
                .map(|f| if f == 0 { Ok(()) } else { Err(fault_of(f)) })
        })
        .unwrap_or(Err(StorageFault::Io))
    }
    fn storage_remove(&mut self, _: &str) -> Result<bool, StorageFault> {
        self.next(H::StorageRemove, |c| match c.u8()? {
            0 => c.bool().map(Ok),
            f => Some(Err(fault_of(f))),
        })
        .unwrap_or(Err(StorageFault::Io))
    }
    fn texture_id(&mut self, _: &str) -> u32 {
        self.next(H::TextureId, Cursor::u32).unwrap_or(0)
    }
    fn asset_read(&self, _: &str) -> Option<Vec<u8>> {
        self.next(H::AssetRead, Cursor::opt_bytes).flatten()
    }
    fn asset_exists(&self, _: &str) -> bool {
        self.next(H::AssetExists, Cursor::bool).unwrap_or(false)
    }
    fn asset_list(&self, _: &str) -> Vec<String> {
        self.next(H::AssetList, |c| {
            let n = c.u32()?;
            (0..n).map(|_| c.str()).collect()
        })
        .unwrap_or_default()
    }
    fn launch_arg(&self, _: &str) -> Option<String> {
        self.next(H::LaunchArg, Cursor::opt_bytes)
            .flatten()
            .and_then(|b| String::from_utf8(b).ok())
    }
    fn unix_seconds(&self) -> u64 {
        self.next(H::UnixSeconds, Cursor::u64).unwrap_or(0)
    }
    fn platform(&self) -> u32 {
        self.next(H::Platform, Cursor::u32).unwrap_or(0)
    }
    fn net_connect(&mut self, _: &str) -> u32 {
        self.next(H::NetConnect, Cursor::u32).unwrap_or(0)
    }
    fn net_state(&mut self, _: u32) -> u32 {
        self.next(H::NetState, Cursor::u32).unwrap_or(0)
    }
    fn net_send(&mut self, _: u32, _: &[u8]) -> i32 {
        self.next(H::NetSend, Cursor::u32).map_or(-3, |v| v as i32)
    }
    fn net_peek(&mut self, _: u32) -> Result<Option<usize>, i32> {
        self.next(H::NetPeek, Cursor::peek).unwrap_or(Err(-3))
    }
    fn net_pop(&mut self, _: u32) -> Option<Vec<u8>> {
        self.next(H::NetPop, Cursor::opt_bytes).flatten()
    }
    fn net_close(&mut self, _: u32) {
        self.next(H::NetClose, |_| Some(()));
    }
    fn http_start(&mut self, _: HttpCall) -> u32 {
        self.next(H::HttpStart, Cursor::u32).unwrap_or(0)
    }
    fn http_peek(&mut self, _: u32) -> Result<Option<usize>, i32> {
        self.next(H::HttpPeek, Cursor::peek).unwrap_or(Err(-3))
    }
    fn http_take(&mut self, _: u32) -> Option<Vec<u8>> {
        self.next(H::HttpTake, Cursor::opt_bytes).flatten()
    }
    fn http_cancel(&mut self, _: u32) {
        self.next(H::HttpCancel, |_| Some(()));
    }
    fn collider_count(&self) -> usize {
        self.next(H::ColliderCount, Cursor::u64).unwrap_or(0) as usize
    }
    fn overlap_aabb(&self, _: [f32; 2], _: [f32; 2]) -> Vec<u32> {
        self.next(H::OverlapAabb, |c| {
            let n = c.u32()?;
            (0..n).map(|_| c.u32()).collect()
        })
        .unwrap_or_default()
    }
    fn raycast(&self, _: [f32; 2], _: [f32; 2], _: f32) -> Option<RayHit> {
        self.next(H::Raycast, |c| match c.u8()? {
            0 => Some(None),
            _ => Some(Some(RayHit {
                entity: c.u32()?,
                distance: c.f32()?,
                point: [c.f32()?, c.f32()?],
                normal: [c.f32()?, c.f32()?],
            })),
        })
        .flatten()
    }
    fn move_aabb(&self, center: [f32; 2], _: [f32; 2], _: [f32; 2]) -> ([f32; 2], u32) {
        self.next(H::MoveAabb, |c| Some(([c.f32()?, c.f32()?], c.u32()?)))
            .unwrap_or((center, 0))
    }
    fn mods_list(&self) -> String {
        self.next(H::ModsList, Cursor::str)
            .unwrap_or_else(|| "[]".into())
    }
    fn mods_digest(&self) -> (u32, [u8; 32]) {
        self.next(H::ModsDigest, |c| {
            let n = c.u32()?;
            let d: [u8; 32] = c.take(32)?.try_into().ok()?;
            Some((n, d))
        })
        .unwrap_or((0, crate::host::EMPTY_MODS_DIGEST))
    }
    fn mods_set_enabled(&mut self, _: &str, _: bool) -> i32 {
        self.next(H::ModsSetEnabled, Cursor::u32)
            .map_or(-6, |v| v as i32)
    }
}

// --------------------------------------------------------------- uppspelning

/// En uppspelad bildruta (mellan två bildrutemarkeringar).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayFrame {
    /// Bildrutans nummer i inspelningen.
    pub frame: u32,
    /// Entiteter i världen när bildrutan spelades in.
    pub entities: u32,
    /// Tid i modulen (anrop och uppspelade värdsvar), millisekunder.
    pub ms: f64,
    /// Förbrukat bränsle (motorns mått på instruktioner).
    pub fuel: u64,
    /// Anrop in i modulen (system, UI, `ymer_spawned`).
    pub calls: u32,
}

/// Kostnaden för ett slags anrop in i modulen under en uppspelning.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallStats {
    pub count: u64,
    /// Bränsle (motorns mått på instruktioner), inklusive värdfunktionernas kopieringsavgifter.
    pub fuel: u64,
    pub ms: f64,
}

/// Sammanfattningen av en uppspelning.
#[derive(Clone, Debug, Default)]
pub struct ReplaySummary {
    /// Per anropat system (namnet ur modulens beskrivning), `ymer_ui` och `ymer_spawned`.
    pub per_call: std::collections::BTreeMap<String, CallStats>,
    /// Antal svar per värdimport (`RandomU32`, `OverlapAabb` ...), för hela uppspelningen.
    pub host_calls: std::collections::BTreeMap<String, u64>,
    pub frames: Vec<ReplayFrame>,
    /// Anrop vars utdata skilde sig från inspelningens (ska vara 0).
    pub mismatches: u32,
    /// Den första skillnaden, i ord.
    pub first_mismatch: Option<String>,
}

/// Spelar upp `trace` (tas över, kopieras inte) mot `module`, som ska vara nyss laddad (samma modulfil som spelades in).
/// `on_frame` får varje bildruta när den är klar (för att visa förloppet). Avbryter vid den
/// första avvikelsen i värdsvaren; en skillnad i utdata räknas och uppspelningen fortsätter.
pub fn replay(
    module: &mut GameModule,
    trace: Vec<u8>,
    mut on_frame: impl FnMut(&ReplayFrame),
) -> Result<ReplaySummary> {
    ensure!(
        trace.starts_with(MAGIC),
        "inte en inspelning (fel inledning)"
    );
    let cursor: SharedCursor = Arc::new(Mutex::new(Cursor {
        data: Arc::new(trace),
        pos: MAGIC.len(),
        diverged: None,
        host_counts: [0; 64],
    }));
    module.set_host(Box::new(ReplayHost {
        cursor: cursor.clone(),
    }));

    let mut summary = ReplaySummary::default();
    let mut current: Option<ReplayFrame> = None;
    let mut fuel_at = module.fuel_spent();
    loop {
        let (kind, at) = {
            let mut c = lock_cursor(&cursor);
            if let Some(why) = c.diverged.take() {
                bail!("uppspelningen avvek: {why}");
            }
            let at = c.pos;
            (c.u8(), at)
        };
        let Some(kind) = kind else { break };
        // Läser anropets indata (utan att hålla låset medan modulen kör).
        let decode = |c: &SharedCursor| -> Result<Call> {
            let mut c = lock_cursor(c);
            let call = match kind {
                R_SYSTEM => Call::System {
                    id: c.u32().context("system-id")?,
                    dt: c.f32().context("dt")?,
                    rows: c.bytes().context("rows")?,
                },
                R_UI => Call::Ui {
                    dt: c.f32().context("dt")?,
                    input: c.bytes().context("UI-indata")?,
                },
                R_SPAWNED => Call::Spawned {
                    token: c.u32().context("token")?,
                    entity: c.u32().context("entitet")?,
                },
                R_FRAME => Call::Frame {
                    frame: c.u32().context("bildruta")?,
                    entities: c.u32().context("entiteter")?,
                },
                other => bail!("okänd post {other:#x} vid byte {at}"),
            };
            Ok(call)
        };
        let call = decode(&cursor)?;
        if let Call::Frame { frame, entities } = call {
            if let Some(done) = current.take() {
                on_frame(&done);
                summary.frames.push(done);
            }
            current = Some(ReplayFrame {
                frame,
                entities,
                ..ReplayFrame::default()
            });
            continue;
        }
        let start = Instant::now();
        let out: Option<Vec<u8>> = match &call {
            Call::System { id, dt, rows } => module.run_system_raw(*id, *dt, rows).ok(),
            Call::Ui { dt, input } => module
                .run_ui(*dt, input)
                .ok()
                .map(|o| o.unwrap_or_default()),
            Call::Spawned { token, entity } => module
                .notify_spawned(*token, *entity)
                .ok()
                .map(|()| Vec::new()),
            Call::Frame { .. } => unreachable!(),
        };
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let fuel_now = module.fuel_spent();
        let key = match &call {
            Call::System { id, .. } => module
                .description()
                .system(*id)
                .map_or_else(|| call.name(), |sys| sys.name.clone()),
            other => other.name(),
        };
        let stats = summary.per_call.entry(key).or_default();
        stats.count += 1;
        stats.fuel += fuel_now.saturating_sub(fuel_at);
        stats.ms += ms;
        let frame = current.get_or_insert_with(ReplayFrame::default);
        frame.ms += ms;
        frame.fuel += fuel_now.saturating_sub(fuel_at);
        frame.calls += 1;
        fuel_at = fuel_now;

        let expected = {
            let mut c = lock_cursor(&cursor);
            if let Some(why) = c.diverged.take() {
                bail!("uppspelningen avvek: {why}");
            }
            ensure!(
                c.u8() == Some(R_RESULT),
                "inspelningen saknar utdata efter anropet vid byte {at}"
            );
            match c.u8().context("utdata")? {
                0 => None,
                _ => Some(c.bytes().context("utdata")?),
            }
        };
        if expected != out {
            summary.mismatches += 1;
            if summary.first_mismatch.is_none() {
                summary.first_mismatch = Some(format!(
                    "{} gav {} byte, inspelningen {} byte",
                    call.name(),
                    out.as_ref().map_or(0, Vec::len),
                    expected.as_ref().map_or(0, Vec::len)
                ));
            }
        }
    }
    if let Some(done) = current.take() {
        on_frame(&done);
        summary.frames.push(done);
    }
    let counts = lock_cursor(&cursor).host_counts;
    for h in ALL_H {
        let n = counts[h as usize];
        if n > 0 {
            summary.host_calls.insert(format!("{h:?}"), n);
        }
    }
    Ok(summary)
}

enum Call {
    System { id: u32, dt: f32, rows: Vec<u8> },
    Ui { dt: f32, input: Vec<u8> },
    Spawned { token: u32, entity: u32 },
    Frame { frame: u32, entities: u32 },
}

impl Call {
    fn name(&self) -> String {
        match self {
            Call::System { id, .. } => format!("system {id}"),
            Call::Ui { .. } => "ymer_ui".into(),
            Call::Spawned { .. } => "ymer_spawned".into(),
            Call::Frame { .. } => "bildruta".into(),
        }
    }
}
