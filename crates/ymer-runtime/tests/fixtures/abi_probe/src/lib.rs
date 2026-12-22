//! Test module for E-6 to E-9 (several queries, filters and markers, spawn handles,
//! `Parent` and `entity` fields) and the host imports of E-10, E-13, E-14 and E-18, compiled to
//! real wasm32 by `tests/abi_probe_e2e.rs`. The `net` system (E-11, E-12) only acts when the
//! launch argument `net_url` is set.

use std::cell::Cell;

use ymer_core::guest::{self, FieldType, Key, ModuleBuilder, Platform, Query, Value};

ymer_core::declare_module!(init);

thread_local! {
    static SPAWNED: Cell<bool> = const { Cell::new(false) };
    static LINKED: Cell<bool> = const { Cell::new(false) };
    static ABI_SPAWNED: Cell<bool> = const { Cell::new(false) };
    static PREFAB: Cell<u32> = const { Cell::new(0) };
    static NET_SPAWNED: Cell<bool> = const { Cell::new(false) };
    /// Slots of the `Net` entity: handle, state, frames received, last frame length, HTTP
    /// id, HTTP status, HTTP body length, failed sends.
    static NET: Cell<[i32; 8]> = const { Cell::new([0; 8]) };
    static PINGED: Cell<bool> = const { Cell::new(false) };
    static MODS_SPAWNED: Cell<bool> = const { Cell::new(false) };
    static PHYS_SPAWNED: Cell<bool> = const { Cell::new(false) };
}

fn init(m: &mut ModuleBuilder) {
    m.component("Hp", &[("v", FieldType::F32)], "{}");
    m.marker("Alive");
    m.component("Link", &[("target", FieldType::Entity)], "{}");

    // Frame 1: an alive entity (Hp 10) and another (Hp 20), each with a token.
    m.system(0, "spawn", &[], &[], |_, rows| {
        if SPAWNED.with(|s| s.replace(true)) {
            return;
        }
        rows.spawn_with_token(1, &[("Hp", &[("v", Value::F32(10.0))]), ("Alive", &[])])
            .unwrap();
        rows.spawn_with_token(2, &[("Hp", &[("v", Value::F32(20.0))])])
            .unwrap();
    });

    // As soon as both ids are known: a child (Hp 30) of the first linking to the second.
    m.system(1, "link", &[], &[], |_, rows| {
        if LINKED.with(|l| l.get()) {
            return;
        }
        let (Some(parent), Some(target)) = (guest::spawned(1), guest::spawned(2)) else {
            return;
        };
        LINKED.with(|l| l.set(true));
        rows.spawn(&[
            ("Hp", &[("v", Value::F32(30.0))]),
            ("Parent", &[("entity", Value::Entity(parent))]),
            ("Link", &[("target", Value::Entity(target))]),
        ])
        .unwrap();
    });

    // Alive entities gain 1 per other entity and 100 per other entity with a parent.
    m.system_queries(
        2,
        "count",
        &[
            Query::new("alive")
                .reads(&["Hp"])
                .writes(&["Hp"])
                .with(&["Alive"]),
            Query::new("others")
                .reads(&["Hp"])
                .without(&["Alive"])
                .optional(&["Parent"]),
        ],
        |_, qs| {
            let (alive, others) = qs.split_at_mut(1);
            let (alive, others) = (&mut alive[0], &others[0]);
            let mut gain = 0.0;
            for r in 0..others.len() {
                gain += if others.has(r, "Parent") { 101.0 } else { 1.0 };
            }
            let hp = alive.field("Hp", "v");
            for r in 0..alive.len() {
                let v = alive.get_f32(r, hp);
                alive.set_f32(r, hp, v + gain);
            }
        },
    );

    // E-10, E-13, E-14, E-18: one `Abi` entity whose slots hold what the host answered.
    m.component("Abi", &[("v", FieldType::I32s(8))], "{}");
    m.system(3, "abi", &["Abi"], &["Abi"], |_, rows| {
        if rows.is_empty() {
            if !ABI_SPAWNED.with(|s| s.replace(true)) {
                rows.spawn(&[("Abi", &[])]).unwrap();
            }
            return;
        }
        if PREFAB.with(|p| p.get()) == 0 {
            let id = guest::scene::spawn("prefab.scene", 0).unwrap_or(u32::MAX);
            PREFAB.with(|p| p.set(id));
        }
        let level = guest::launch_arg("level").map_or(-1, |v| v.len() as i32);
        let platform = match guest::platform() {
            Platform::Native => 1,
            Platform::Web => 2,
            Platform::Nintendo3ds => 3,
            Platform::Unknown => 0,
        };
        let world =
            guest::screen_to_world(150.0, 25.0).map_or(-999, |(x, _, _)| (x * 100.0) as i32);
        let slots = [
            level,
            platform,
            guest::text_input().len() as i32,
            world,
            PREFAB.with(|p| p.get()) as i32,
            guest::scene::current().len() as i32,
            i32::from(guest::key_pressed(Key::F5)),
            (guest::mouse_wheel().1 * 10.0) as i32,
        ];
        let f = rows.field("Abi", "v");
        for (i, v) in slots.into_iter().enumerate() {
            rows.set_i32_at(0, f, i, v);
        }
    });

    // E-11, E-12: connect to `net_url`, send "ping" once open, echo every frame back as
    // "echo:<frame>", and POST "hello" to `http_url` once.
    m.component("Net", &[("v", FieldType::I32s(8))], "{}");
    m.system(4, "net", &["Net"], &["Net"], |_, rows| {
        let Some(url) = guest::launch_arg("net_url") else {
            return;
        };
        if rows.is_empty() {
            if !NET_SPAWNED.with(|s| s.replace(true)) {
                rows.spawn(&[("Net", &[])]).unwrap();
            }
            return;
        }
        let mut v = NET.with(|n| n.get());
        if v[0] == 0 {
            v[0] = guest::net::connect(&url).map_or(-1, |h| h as i32);
            let http_url = guest::launch_arg("http_url").unwrap_or_default();
            v[4] = guest::http::start("POST", &http_url, &[("X-Probe", "1")], b"hello")
                .map_or(-1, |id| id as i32);
        }
        if v[0] > 0 {
            let h = v[0] as u32;
            let state = guest::net::state(h);
            v[1] = state as i32;
            if state == guest::net::NetState::Open && !PINGED.with(|p| p.replace(true)) {
                v[7] += i32::from(guest::net::send(h, b"ping").is_err());
            }
            while let Some(frame) = guest::net::recv(h) {
                v[2] += 1;
                v[3] = frame.len() as i32;
                let echo = [&b"echo:"[..], &frame].concat();
                v[7] += i32::from(guest::net::send(h, &echo).is_err());
            }
        }
        if v[4] > 0 && v[5] == 0 {
            match guest::http::poll(v[4] as u32) {
                guest::http::Poll::Pending => {}
                guest::http::Poll::Done(r) => {
                    v[5] = i32::from(r.status);
                    v[6] = r.body.len() as i32;
                }
                guest::http::Poll::Failed => v[5] = -1,
            }
        }
        NET.with(|n| n.set(v));
        let f = rows.field("Net", "v");
        for (i, x) in v.into_iter().enumerate() {
            rows.set_i32_at(0, f, i, x);
        }
    });

    // E-17: one `Mods` entity: number of listed mods, active count, first digest byte, the
    // listed digest of mod "b" matches `ModPack::digest` (first byte), set_enabled("b", off).
    m.component("Mods", &[("v", FieldType::I32s(5))], "{}");
    m.system(5, "mods", &["Mods"], &["Mods"], |_, rows| {
        if rows.is_empty() {
            if !MODS_SPAWNED.with(|s| s.replace(true)) {
                rows.spawn(&[("Mods", &[])]).unwrap();
            }
            return;
        }
        let list = guest::mods::list();
        let (count, digest) = guest::mods::digest();
        let b = list.iter().find(|m| m.id == "b");
        let slots = [
            list.len() as i32,
            count as i32,
            i32::from(digest[0]),
            b.map_or(-1, |m| i32::from(m.digest[0])),
            match guest::mods::set_enabled("b", false) {
                Ok(()) => 0,
                Err(guest::mods::ModsError::NotFound) => -1,
                Err(guest::mods::ModsError::InvalidId) => -3,
                Err(guest::mods::ModsError::Unavailable) => -6,
            },
        ];
        let f = rows.field("Mods", "v");
        for (i, v) in slots.into_iter().enumerate() {
            rows.set_i32_at(0, f, i, v);
        }
    });

    // E-15: a wall (static collider at x = 10, half 1) and a `Phys` entity whose slots hold
    // overlap count, its first id, raycast id and distance x 100, move_aabb x x 100 and contacts.
    m.component("Phys", &[("v", FieldType::I32s(6))], "{}");
    m.system(6, "phys", &["Phys"], &["Phys"], |_, rows| {
        if rows.is_empty() {
            if !PHYS_SPAWNED.with(|s| s.replace(true)) {
                rows.spawn(&[("Phys", &[])]).unwrap();
                rows.spawn(&[
                    (
                        "Transform",
                        &[
                            ("translation", Value::F32s(vec![10.0, 0.0, 0.0])),
                            ("rotation", Value::F32s(vec![0.0, 0.0, 0.0, 1.0])),
                            ("scale", Value::F32s(vec![1.0, 1.0, 1.0])),
                        ],
                    ),
                    (
                        "Collider",
                        &[("half_extents", Value::F32s(vec![1.0, 1.0, 1.0]))],
                    ),
                ])
                .unwrap();
            }
            return;
        }
        use guest::physics;
        let hits = physics::overlap_aabb((10.0, 0.0), (0.5, 0.5));
        let ray = physics::raycast((0.0, 0.0), (1.0, 0.0), 100.0);
        let moved = physics::move_aabb((0.0, 0.0), (0.5, 0.5), (20.0, 0.0));
        let slots = [
            hits.len() as i32,
            hits.first().map_or(-1, |id| *id as i32),
            ray.map_or(-1, |h| h.entity as i32),
            ray.map_or(-1, |h| (h.distance * 100.0) as i32),
            moved.map_or(-1, |((x, _), _)| (x * 100.0) as i32),
            moved.map_or(-1, |(_, c)| c as i32),
        ];
        let f = rows.field("Phys", "v");
        for (i, v) in slots.into_iter().enumerate() {
            rows.set_i32_at(0, f, i, v);
        }
    });
}
