//! Reference module for Ymer 2.0. Deliberately generic: three components and
//! two systems, written as ordinary Rust on top of `ymer_core::guest`.

use std::cell::Cell;
use std::rc::Rc;

use ymer_core::guest::{self, Anchor, FieldType, ModuleBuilder, Ui, UiCtx, UiNode, ui::Size};

ymer_core::declare_module!(init, ui);

fn init(m: &mut ModuleBuilder) {
    m.component("Position", &[("pos", FieldType::F32s(3))], r#"{"pos":[0.0,0.0,0.0]}"#);
    // Mods may read and write Position (docs/mods.md); the rest stays private to the game.
    m.public("Position");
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

    // The HUD's "Reset" button sets this flag; the next frame the lifetime system
    // restarts every timer (a write to a module component) and clears it.
    let reset = Rc::new(Cell::new(false));
    let reset_flag = Rc::clone(&reset);

    // Counts Lifetime down and despawns the entity when it reaches zero.
    m.system(1, "lifetime", &["Lifetime"], &["Lifetime"], move |dt, rows| {
        let seconds = rows.field("Lifetime", "seconds");
        let restart = reset_flag.replace(false);
        for r in 0..rows.len() {
            if restart {
                rows.set_f32(r, seconds, 3.0);
                continue;
            }
            let left = rows.get_f32(r, seconds) - dt;
            rows.set_f32(r, seconds, left.max(0.0));
            if left <= 0.0 {
                let entity = rows.entity(r);
                rows.despawn(entity);
            }
        }
    });

    m.ui(hud(reset, Rc::new(Cell::new(0))));
}

/// A tiny generic HUD: a clock, a progress bar that cycles every ten seconds, and a
/// "Reset" button that asks the lifetime system to restart its timers.
fn hud(reset: Rc<Cell<bool>>, resets: Rc<Cell<u32>>) -> impl FnMut(&mut UiCtx) -> Ui {
    move |ctx| {
        if ctx.clicked("reset") {
            reset.set(true);
            resets.set(resets.get() + 1);
        }
        let t = guest::time_seconds();
        Ui::new()
            .label(&format!("time {t:.1} s"), |n| {
                n.id("clock").anchor(Anchor::TopLeft).offset(12.0, 10.0).font_size(20.0).color("#e6dcc8")
            })
            .panel(|p| {
                p.anchor(Anchor::BottomLeft)
                    .offset(12.0, -12.0)
                    .padding(10.0)
                    .gap(8.0)
                    .background("#14161ccc")
                    .radius(4.0)
                    .child(UiNode::label(&format!("resets {}", resets.get())).color("#a8adb8"))
                    .child(UiNode::bar(((t % 10.0) / 10.0) as f32).size(Size::Px(160.0), Size::Px(8.0)).fill("#9b3a3a"))
                    .child(UiNode::button("reset", "Reset").size(Size::Px(160.0), Size::Px(30.0)))
            })
    }
}
