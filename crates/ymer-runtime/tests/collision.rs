//! E-15: the collision queries as pure functions (`ymer_runtime::collision::CollisionWorld`):
//! the same world and arguments always give the same answer, in any input order.

use ymer_runtime::collision::{ColliderBox, CollisionWorld};
use ymer_script::{CONTACT_DOWN, CONTACT_RIGHT, RayHit};

fn b(entity: u32, min: [f32; 2], max: [f32; 2], is_static: bool) -> ColliderBox {
    ColliderBox {
        entity,
        min,
        max,
        is_static,
    }
}

/// A floor (1), a wall (2), a crate (3, a body) and a coin (7) on the floor.
fn level() -> Vec<ColliderBox> {
    vec![
        b(7, [4.0, 0.0], [4.5, 0.5], true),
        b(2, [6.0, 0.0], [7.0, 5.0], true),
        b(1, [-10.0, -1.0], [10.0, 0.0], true),
        b(3, [1.0, 0.0], [2.0, 1.0], false),
    ]
}

#[test]
fn overlap_lists_ids_in_ascending_order_and_touching_does_not_count() {
    let w = CollisionWorld::new(level());
    assert_eq!(w.len(), 4);
    assert_eq!(w.overlap([4.2, 0.2], [0.1, 0.1]), vec![7]);
    assert_eq!(w.overlap([1.5, -0.1], [0.6, 0.2]), vec![1, 3]);
    assert_eq!(
        w.overlap([5.5, 2.0], [0.5, 0.5]),
        Vec::<u32>::new(),
        "touches the wall only"
    );
    let mut reversed = level();
    reversed.reverse();
    assert_eq!(
        CollisionWorld::new(reversed).overlap([0.0, 0.0], [100.0, 100.0]),
        vec![1, 2, 3, 7]
    );
}

#[test]
fn raycast_finds_the_nearest_box_and_skips_the_one_it_starts_in() {
    let w = CollisionWorld::new(level());
    let hit = w.raycast([1.5, 0.25], [1.0, 0.0], 100.0).unwrap();
    assert_eq!(
        hit,
        RayHit {
            entity: 7,
            distance: 2.5,
            point: [4.0, 0.25],
            normal: [-1.0, 0.0]
        },
        "starts inside the crate (3), which is skipped; the coin is first"
    );
    let down = w.raycast([0.0, 3.0], [0.0, -1.0], 100.0).unwrap();
    assert_eq!(
        (down.entity, down.distance, down.normal),
        (1, 3.0, [0.0, 1.0])
    );
    assert_eq!(w.raycast([0.0, 3.0], [0.0, -1.0], 2.9), None, "too short");
    assert_eq!(
        w.raycast([0.0, 3.0], [0.0, 1.0], 100.0),
        None,
        "nothing above"
    );
}

#[test]
fn move_aabb_stops_against_static_boxes_only() {
    let w = CollisionWorld::new(level());
    // A player (half 0.25) at (0, 0.25) running right 20 units: passes through the crate (a
    // body) and the coin's top? No: the coin is static and in the way at x = 4.
    let (pos, contacts) = w.move_aabb([0.0, 0.25], [0.25, 0.25], [20.0, -1.0]);
    assert_eq!(pos, [3.75, 0.25]);
    assert_eq!(contacts, CONTACT_RIGHT | CONTACT_DOWN);
    // Above the coin it reaches the wall.
    let (pos, contacts) = w.move_aabb([0.0, 2.0], [0.25, 0.25], [20.0, 0.0]);
    assert_eq!((pos, contacts), ([5.75, 2.0], CONTACT_RIGHT));
}

#[test]
fn the_queries_are_pure_and_repeatable_for_prediction() {
    let w = CollisionWorld::new(level());
    let mut reversed = level();
    reversed.reverse();
    let r = CollisionWorld::new(reversed);
    // Replay 120 predicted steps twice, in both worlds: bit-identical answers.
    let replay = |w: &CollisionWorld| {
        let mut p = [0.0f32, 3.0];
        let mut v = [3.0f32, 0.0];
        let mut trace = Vec::new();
        for _ in 0..120 {
            v[1] -= 20.0 / 60.0;
            let (np, c) = w.move_aabb(p, [0.25, 0.25], [v[0] / 60.0, v[1] / 60.0]);
            if c & CONTACT_DOWN != 0 {
                v[1] = 0.0;
            }
            p = np;
            trace.push((p[0].to_bits(), p[1].to_bits(), c));
        }
        trace
    };
    let a = replay(&w);
    assert_eq!(a, replay(&w));
    assert_eq!(a, replay(&r));
    let last = a.last().unwrap();
    assert_eq!(f32::from_bits(last.1), 0.25, "landed on the floor");
}
