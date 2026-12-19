//! E-15 guest helpers (`guest::physics`), answered on native by `guest::test_host`, and the
//! guest's engine table entries for `Collider` and `RigidBody`.

use ymer_core::guest::physics::{self, CONTACT_DOWN, RayHit};
use ymer_core::guest::{self, test_host};

#[test]
fn queries_go_to_the_host_and_invalid_arguments_are_refused() {
    test_host::reset();
    assert!(physics::overlap_aabb((0.0, 0.0), (1.0, 1.0)).is_empty());
    assert_eq!(physics::raycast((0.0, 0.0), (1.0, 0.0), 10.0), None);
    assert_eq!(
        physics::move_aabb((1.0, 2.0), (0.5, 0.5), (3.0, -1.0)),
        Some(((4.0, 1.0), 0)),
        "nothing in the way"
    );

    let ids: Vec<u32> = (1..=600).collect();
    let hit = RayHit {
        entity: 9,
        distance: 2.0,
        point: (2.0, 0.0),
        normal: (-1.0, 0.0),
    };
    test_host::set(|h| {
        h.overlap_ids = ids.clone();
        h.ray_hit = Some(hit);
        h.moved = Some(((3.0, 0.5), CONTACT_DOWN));
    });
    assert_eq!(
        physics::overlap_aabb((0.0, 0.0), (1.0, 1.0)),
        ids,
        "grows past the first buffer"
    );
    assert_eq!(physics::raycast((0.0, 0.0), (5.0, 0.0), 10.0), Some(hit));
    assert_eq!(
        physics::move_aabb((0.0, 0.0), (0.5, 0.5), (3.0, -1.0)),
        Some(((3.0, 0.5), CONTACT_DOWN))
    );

    assert!(physics::overlap_aabb((f32::NAN, 0.0), (1.0, 1.0)).is_empty());
    assert_eq!(physics::raycast((0.0, 0.0), (0.0, 0.0), 10.0), None);
    assert_eq!(
        physics::move_aabb((0.0, 0.0), (-1.0, 0.5), (1.0, 0.0)),
        None
    );
}

#[test]
fn collider_and_rigid_body_are_engine_components_5_and_6() {
    let names: Vec<&str> = guest::ENGINE_COMPONENTS.iter().map(|(n, _)| *n).collect();
    assert_eq!(names[5..7], ["Collider", "RigidBody"]);
}
