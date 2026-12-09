//! E-15: collision queries (ABI imports `overlap_aabb`, `raycast`, `move_aabb`; see
//! `docs/abi.md`, "Collision"). They look at the colliders (`Collider`, engine component 5) as
//! they were at the start of the frame, in the x/y plane, and change nothing: the same
//! arguments give the same answer every time in a frame, so a module can call
//! [`move_aabb`] again and again to predict or replay movement. On native (unit tests) the
//! calls go to [`super::test_host`] (`overlap_ids`, `ray_hit`, `moved`).

/// [`move_aabb`] was stopped moving towards -x.
pub const CONTACT_LEFT: u32 = 1;
/// Stopped towards +x.
pub const CONTACT_RIGHT: u32 = 2;
/// Stopped towards -y (standing on something).
pub const CONTACT_DOWN: u32 = 4;
/// Stopped towards +y.
pub const CONTACT_UP: u32 = 8;

/// What [`raycast`] hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub entity: u32,
    pub distance: f32,
    pub point: (f32, f32),
    /// Out of the side that was hit (one axis, length 1).
    pub normal: (f32, f32),
}

fn finite(v: &[f32]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// The entities (ids, ascending) whose collider box overlaps the box `center` ± `half`;
/// touching does not count. Empty for invalid arguments (not finite, negative `half`).
pub fn overlap_aabb(center: (f32, f32), half: (f32, f32)) -> Vec<u32> {
    if !finite(&[center.0, center.1, half.0, half.1]) || half.0 < 0.0 || half.1 < 0.0 {
        return Vec::new();
    }
    let mut buf = vec![0u32; 64];
    loop {
        #[cfg(target_arch = "wasm32")]
        let n = unsafe {
            super::host::ymer_overlap_aabb(
                center.0,
                center.1,
                half.0,
                half.1,
                buf.as_mut_ptr() as usize as u32,
                (buf.len() * 4) as u32,
            )
        };
        #[cfg(not(target_arch = "wasm32"))]
        let n = super::test_host::overlap_aabb(&mut buf);
        if n < 0 {
            return Vec::new();
        }
        let n = n as usize;
        if n <= buf.len() {
            buf.truncate(n);
            return buf;
        }
        buf = vec![0u32; n];
    }
}

/// The nearest collider along the ray from `origin` in the direction `dir` (any length but
/// zero) within `max`. Colliders that contain `origin` are skipped, so a figure can cast from
/// its own centre.
pub fn raycast(origin: (f32, f32), dir: (f32, f32), max: f32) -> Option<RayHit> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut out = [0u32; 6];
        let entity = unsafe {
            super::host::ymer_raycast(
                origin.0,
                origin.1,
                dir.0,
                dir.1,
                max,
                out.as_mut_ptr() as usize as u32,
            )
        };
        let f = |i: usize| f32::from_bits(out[i]);
        (entity != 0).then(|| RayHit {
            entity,
            distance: f(1),
            point: (f(2), f(3)),
            normal: (f(4), f(5)),
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt();
        if !finite(&[origin.0, origin.1, dir.0, dir.1, max]) || max < 0.0 || len <= 0.0 {
            return None;
        }
        super::test_host::with(|h| h.ray_hit)
    }
}

/// Moves the box `center` ± `half` by `delta` against static colliders (a `Collider` without
/// `RigidBody`), x first and then y, and stops flush against what is in the way; the swept
/// AABB of the engine's own physics. The new centre and the contact bits ([`CONTACT_LEFT`]
/// ...). `None` for invalid arguments.
pub fn move_aabb(
    center: (f32, f32),
    half: (f32, f32),
    delta: (f32, f32),
) -> Option<((f32, f32), u32)> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut out = [0.0f32; 2];
        let code = unsafe {
            super::host::ymer_move_aabb(
                center.0,
                center.1,
                half.0,
                half.1,
                delta.0,
                delta.1,
                out.as_mut_ptr() as usize as u32,
            )
        };
        (code >= 0).then_some(((out[0], out[1]), code as u32))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !finite(&[center.0, center.1, half.0, half.1, delta.0, delta.1])
            || half.0 < 0.0
            || half.1 < 0.0
        {
            return None;
        }
        Some(super::test_host::with(|h| {
            h.moved
                .unwrap_or(((center.0 + delta.0, center.1 + delta.1), 0))
        }))
    }
}
