//! Example mod module (docs/mods.md, "Mods with code").
//!
//! Adds a `Bob` component (the host names it `bob/Bob` in scenes) and one system that
//! makes every entity with both `bob/Bob` and the sandbox's public `Position` oscillate
//! up and down. `Position` belongs to the game; the mod declares it as `game:Position`
//! with the same schema, which the host checks at load.

use ymer_core::guest::{FieldType, ModuleBuilder};

ymer_core::declare_module!(init);

fn init(m: &mut ModuleBuilder) {
    // Plain names here; the host registers them as `bob/<Name>`.
    m.component(
        "Bob",
        &[
            ("amplitude", FieldType::F32),
            ("speed", FieldType::F32),
            ("phase", FieldType::F32),
        ],
        r#"{"amplitude":0.5,"speed":2.0,"phase":0.0}"#,
    );
    m.game_component("Position", &[("pos", FieldType::F32s(3))]);

    m.system(
        0,
        "bob",
        &["Bob", "game:Position"],
        &["Bob", "game:Position"],
        |dt, rows| {
            let amplitude = rows.field("Bob", "amplitude");
            let speed = rows.field("Bob", "speed");
            let phase = rows.field("Bob", "phase");
            let pos = rows.field("game:Position", "pos");
            for r in 0..rows.len() {
                let (a, s, p) = (
                    rows.get_f32(r, amplitude),
                    rows.get_f32(r, speed),
                    rows.get_f32(r, phase),
                );
                let next = p + s * dt;
                // Move by the change of the offset, so the entity oscillates around
                // wherever the game's own systems put it.
                let mut at = rows.get_f32s::<3>(r, pos);
                at[1] += a * (next.sin() - p.sin());
                rows.set_f32s(r, pos, at);
                rows.set_f32(r, phase, next);
            }
        },
    );
}
