//! E-15: `physics::move_box`, the swept AABB move that `step_physics` and the module's
//! `move_aabb` share: one axis at a time, flush against what stops it, independent of the
//! order the obstacles come in.

use ymer_core::Vec3;
use ymer_core::physics::{Contacts, move_box};

fn wall(min: [f32; 3], max: [f32; 3]) -> (Vec3, Vec3) {
    (Vec3::from(min), Vec3::from(max))
}

#[test]
fn a_fast_box_stops_flush_against_a_wall() {
    let walls = [wall([2.0, -5.0, -5.0], [3.0, 5.0, 5.0])];
    let (pos, c) = move_box(
        &walls,
        Vec3::splat(0.5),
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::new(10.0, 0.0, 0.0),
    );
    assert_eq!(pos, Vec3::new(1.5, 0.0, 0.0), "no gap, no tunnelling");
    assert_eq!(
        c,
        Contacts {
            right: true,
            ..Contacts::default()
        }
    );
}

#[test]
fn a_box_slides_along_the_floor_and_reports_it() {
    let floor = [wall([-50.0, -1.0, -5.0], [50.0, 0.0, 5.0])];
    let (pos, c) = move_box(
        &floor,
        Vec3::splat(0.5),
        Vec3::ZERO,
        Vec3::new(0.0, 0.7, 0.0),
        Vec3::new(3.0, -2.0, 0.0),
    );
    assert_eq!(pos, Vec3::new(3.0, 0.5, 0.0));
    assert!(c.down && !c.left && !c.right && !c.up);
}

#[test]
fn the_offset_moves_the_box_not_the_answer() {
    let walls = [wall([2.0, -5.0, -5.0], [3.0, 5.0, 5.0])];
    let (pos, _) = move_box(
        &walls,
        Vec3::splat(0.5),
        Vec3::new(0.25, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::new(10.0, 0.0, 0.0),
    );
    assert_eq!(pos.x, 1.25);
}

#[test]
fn the_order_of_obstacles_does_not_matter() {
    let mut walls = vec![
        wall([4.0, -5.0, -5.0], [5.0, 5.0, 5.0]),
        wall([2.0, -5.0, -5.0], [3.0, 5.0, 5.0]),
        wall([-50.0, -3.0, -5.0], [50.0, -2.0, 5.0]),
    ];
    let go = |w: &[(Vec3, Vec3)]| {
        move_box(
            w,
            Vec3::splat(0.5),
            Vec3::ZERO,
            Vec3::ZERO,
            Vec3::new(9.0, -9.0, 0.0),
        )
    };
    let a = go(&walls);
    walls.reverse();
    assert_eq!(go(&walls), a);
    assert_eq!(a.0, Vec3::new(1.5, -1.5, 0.0));
}

#[test]
fn a_box_already_overlapping_is_not_pushed_out_or_stuck_moving_away() {
    let walls = [wall([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0])];
    let (pos, _) = move_box(
        &walls,
        Vec3::splat(0.5),
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, 0.0),
    );
    assert_eq!(pos, Vec3::ZERO);
}
