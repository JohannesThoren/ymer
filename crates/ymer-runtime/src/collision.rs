//! E-15: kollisionsfrågor åt modulen (`overlap_aabb`, `raycast`, `move_aabb` i `docs/abi.md`,
//! "Collision").
//!
//! [`CollisionWorld`] är en ögonblicksbild av världens kolliderare i x/y-planet (z bortses
//! från), tagen en gång per bildruta. Frågorna är rena funktioner av bilden och argumenten:
//! inget flyttas, och samma bild och samma argument ger alltid samma svar, bit för bit,
//! oavsett i vilken ordning kolliderarna kom (de sorteras efter entitets-id). Därför kan en
//! modul anropa `move_aabb` om och om igen för förutsägelse och omspelning i nätspel.
//! `move_aabb` använder samma svepta AABB som motorns fysik ([`ymer_core::physics::move_box`]).

use bevy_ecs::prelude::*;
use ymer_core::{Collider, RigidBody, Transform, Vec3};
use ymer_script::{CONTACT_DOWN, CONTACT_LEFT, CONTACT_RIGHT, CONTACT_UP, RayHit};

/// En kolliderares låda i världen (x/y).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderBox {
    /// Entitetens id som modulerna ser.
    pub entity: u32,
    pub min: [f32; 2],
    pub max: [f32; 2],
    /// Utan `RigidBody`: statisk geometri, det enda som stoppar `move_aabb` (som i fysiken).
    pub is_static: bool,
}

/// Kolliderarna vid ett ögonblick, sorterade efter entitets-id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionWorld {
    boxes: Vec<ColliderBox>,
}

impl CollisionWorld {
    pub fn new(mut boxes: Vec<ColliderBox>) -> CollisionWorld {
        boxes.sort_by_key(|b| b.entity);
        CollisionWorld { boxes }
    }

    pub fn boxes(&self) -> &[ColliderBox] {
        &self.boxes
    }

    pub fn len(&self) -> usize {
        self.boxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// Id:n (stigande) för lådor som överlappar lådan `center` ± `half`; att nudda räknas inte.
    pub fn overlap(&self, center: [f32; 2], half: [f32; 2]) -> Vec<u32> {
        let (lo, hi) = (
            [center[0] - half[0], center[1] - half[1]],
            [center[0] + half[0], center[1] + half[1]],
        );
        self.boxes
            .iter()
            .filter(|b| {
                lo[0] < b.max[0] && hi[0] > b.min[0] && lo[1] < b.max[1] && hi[1] > b.min[1]
            })
            .map(|b| b.entity)
            .collect()
    }

    /// Närmaste låda längs strålen (`dir` är en enhetsvektor) inom `max`. Lådor som innehåller
    /// `origin` (kanten inräknad) hoppas över, så en figur kan kasta från sin egen mitt. Att
    /// snudda en kant räknas som träff. Lika avstånd: lägsta id. Normalen pekar ut från sidan
    /// som träffades (x vid ett hörn).
    pub fn raycast(&self, origin: [f32; 2], dir: [f32; 2], max: f32) -> Option<RayHit> {
        let mut best: Option<RayHit> = None;
        for b in &self.boxes {
            let inside = (0..2).all(|i| b.min[i] <= origin[i] && origin[i] <= b.max[i]);
            if inside {
                continue;
            }
            let mut enter = f32::NEG_INFINITY;
            let mut exit = f32::INFINITY;
            let mut enter_axis = 0;
            let mut miss = false;
            for i in 0..2 {
                if dir[i] == 0.0 {
                    if origin[i] < b.min[i] || origin[i] > b.max[i] {
                        miss = true;
                    }
                    continue;
                }
                let t1 = (b.min[i] - origin[i]) / dir[i];
                let t2 = (b.max[i] - origin[i]) / dir[i];
                let (near, far) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
                if near > enter || (near == enter && i == 0) {
                    enter = near;
                    enter_axis = i;
                }
                exit = exit.min(far);
            }
            if miss || enter > exit || enter < 0.0 || enter > max {
                continue;
            }
            if best.is_some_and(|h| h.distance <= enter) {
                continue;
            }
            let mut normal = [0.0, 0.0];
            normal[enter_axis] = if dir[enter_axis] > 0.0 { -1.0 } else { 1.0 };
            best = Some(RayHit {
                entity: b.entity,
                distance: enter,
                point: [origin[0] + dir[0] * enter, origin[1] + dir[1] * enter],
                normal,
            });
        }
        best
    }

    /// Flyttar lådan `center` ± `half` med `delta` mot de statiska lådorna, x först och sedan y,
    /// kant mot kant (svept, så inget hoppas över). Nya mitten och kontaktbitarna
    /// (`CONTACT_LEFT` 1, `CONTACT_RIGHT` 2, `CONTACT_DOWN` 4, `CONTACT_UP` 8).
    pub fn move_aabb(&self, center: [f32; 2], half: [f32; 2], delta: [f32; 2]) -> ([f32; 2], u32) {
        let obstacles: Vec<(Vec3, Vec3)> = self
            .boxes
            .iter()
            .filter(|b| b.is_static)
            .map(|b| {
                (
                    Vec3::new(b.min[0], b.min[1], f32::NEG_INFINITY),
                    Vec3::new(b.max[0], b.max[1], f32::INFINITY),
                )
            })
            .collect();
        let (pos, c) = ymer_core::physics::move_box(
            &obstacles,
            Vec3::new(half[0], half[1], 1.0),
            Vec3::ZERO,
            Vec3::new(center[0], center[1], 0.0),
            Vec3::new(delta[0], delta[1], 0.0),
        );
        let bits = [
            (c.left, CONTACT_LEFT),
            (c.right, CONTACT_RIGHT),
            (c.down, CONTACT_DOWN),
            (c.up, CONTACT_UP),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |acc, (_, bit)| acc | bit);
        ([pos.x, pos.y], bits)
    }

    /// Ögonblicksbilden av `world`: varje entitet med `Collider`, placerad efter sin
    /// `Transform`-kedja (förälderns transformer inräknade, som fysiken ser `GlobalTransform`);
    /// `id_of` ger id:t modulerna ser.
    pub(crate) fn of(world: &mut World, mut id_of: impl FnMut(&World, Entity) -> u32) -> Self {
        let mut found = Vec::new();
        let mut q = world.query::<(Entity, &Collider, Has<RigidBody>)>();
        for (e, c, body) in q.iter(world) {
            found.push((e, *c, body));
        }
        let mut boxes = Vec::with_capacity(found.len());
        for (e, c, body) in found {
            let p = world_translation(world, e) + c.offset;
            boxes.push(ColliderBox {
                entity: id_of(world, e),
                min: [p.x - c.half_extents.x, p.y - c.half_extents.y],
                max: [p.x + c.half_extents.x, p.y + c.half_extents.y],
                is_static: !body,
            });
        }
        CollisionWorld::new(boxes)
    }
}

/// Entitetens position i världen ur `Transform`-kedjan (föräldrarnas matriser inräknade).
fn world_translation(world: &World, entity: Entity) -> Vec3 {
    let mut m = ymer_core::Mat4::IDENTITY;
    let mut cursor = Some(entity);
    // Föräldrakedjan är cykelfri (E-9), gränsen är bara ett skydd.
    for _ in 0..4096 {
        let Some(e) = cursor else { break };
        if let Some(t) = world.get::<Transform>(e) {
            m = t.matrix() * m;
        }
        cursor = world.get::<ChildOf>(e).map(|c| c.0);
    }
    m.w_axis.truncate()
}
