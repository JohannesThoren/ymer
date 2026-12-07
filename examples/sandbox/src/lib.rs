//! Reference module for Ymer 2.0. Deliberately generic: three components and
//! two systems, written as ordinary Rust on top of `ymer_core::guest`.

use ymer_core::guest::{FieldType, ModuleBuilder};

ymer_core::declare_module!(init);

fn init(m: &mut ModuleBuilder) {
    m.component("Position", &[("pos", FieldType::F32s(3))], r#"{"pos":[0.0,0.0,0.0]}"#);
    m.component("Velocity", &[("vel", FieldType::F32s(3))], r#"{"vel":[0.0,0.0,0.0]}"#);
    m.component("Lifetime", &[("seconds", FieldType::F32)], r#"{"seconds":1.0}"#);

    // Moves every entity that has both Velocity and Position.
    m.system(0, "movement", &["Velocity"], &["Position"], |dt, rows| {
        let vel = rows.field("Velocity", "vel");
        let pos = rows.field("Position", "pos");
        for r in 0..rows.len() {
            let v = rows.get_f32s::<3>(r, vel);
            let mut p = rows.get_f32s::<3>(r, pos);
            for i in 0..3 {
                p[i] += v[i] * dt;
            }
            rows.set_f32s(r, pos, p);
        }
    });

    // Copies Position into the engine's Transform for entities that have both
    // (an engine component named in a system list, see docs/abi.md).
    m.system(2, "sync_transform", &["Position"], &["Transform"], |_, rows| {
        let pos = rows.field("Position", "pos");
        let translation = rows.field("Transform", "translation");
        for r in 0..rows.len() {
            let p = rows.get_f32s::<3>(r, pos);
            rows.set_f32s(r, translation, p);
        }
    });

    // Counts Lifetime down and despawns the entity when it reaches zero.
    m.system(1, "lifetime", &["Lifetime"], &["Lifetime"], |dt, rows| {
        let seconds = rows.field("Lifetime", "seconds");
        for r in 0..rows.len() {
            let left = rows.get_f32(r, seconds) - dt;
            rows.set_f32(r, seconds, left.max(0.0));
            if left <= 0.0 {
                let entity = rows.entity(r);
                rows.despawn(entity);
            }
        }
    });
}
