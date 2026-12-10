//! E-32: sprites are drawn at their texture's own colour; only meshes take the sun.
//!
//! A 1x1 texture on a quad that faces the camera, once as a sprite (`sprite_items`) and once
//! as a mesh (`items`), with the default `light_dir`.

use ymer_core::{Camera, Color, Mat4, Vec3};
use ymer_gfx::{Backend, DrawItem, RenderList, primitives};
use ymer_render_soft::SoftRenderer;

const TEXEL: [u8; 4] = [200, 120, 40, 255];

/// The centre pixel of a 32x32 image with the quad in `sprites` or `meshes`.
fn centre(as_sprite: bool) -> [u8; 4] {
    let mut r = SoftRenderer::new(32, 32);
    let quad = r.add_mesh(&primitives::quad(1.0), "quad");
    let tex = r.add_texture(&TEXEL, 1, 1, "texel");
    let mut list = RenderList {
        // An orthographic camera looking down -z, 4 units across: the 2x2 quad fills the middle.
        view_proj: Camera::orthographic_2d(4.0).projection(1.0)
            * Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0)),
        clear_color: Color::rgb(0.0, 0.0, 0.0),
        ..RenderList::default()
    };
    let item = DrawItem::new(quad, tex, Mat4::from_scale(Vec3::splat(2.0)), Color::WHITE);
    if as_sprite {
        list.sprite_items.push(item);
    } else {
        list.items.push(item);
    }
    r.render(&list).unwrap();
    let rgba = r.rgba8();
    let at = (16 * 32 + 16) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

#[test]
fn a_sprite_keeps_its_texture_colour() {
    assert_eq!(centre(true), TEXEL);
}

#[test]
fn a_mesh_is_still_shaded_by_the_sun() {
    let lit = centre(false);
    assert!(
        lit[0] < TEXEL[0] && lit[1] < TEXEL[1] && lit[2] < TEXEL[2] && lit[0] > 0,
        "a quad facing +z is not fully lit by the default sun: {lit:?}"
    );
}
