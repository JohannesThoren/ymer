//! Test module for E-6 to E-9 (several queries, filters and markers, spawn handles,
//! `Parent` and `entity` fields), compiled to real wasm32 by `tests/abi_probe_e2e.rs`.

use std::cell::Cell;

use ymer_core::guest::{self, FieldType, ModuleBuilder, Query, Value};

ymer_core::declare_module!(init);

thread_local! {
    static SPAWNED: Cell<bool> = const { Cell::new(false) };
    static LINKED: Cell<bool> = const { Cell::new(false) };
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
}
