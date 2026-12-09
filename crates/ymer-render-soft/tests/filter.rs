//! Texture filtering in the software renderer (E-5 honours `texture_filter` from `game.ron`).

use ymer_core::{Color, Mat4, TextureId, Vec3};
use ymer_gfx::{Backend, DrawItem, RenderList, primitives};
use ymer_render_soft::{SoftRenderer, TextureFilter};

/// A 2x1 texture, black then white, stretched over a 64x16 screen in the UI pass (pixels).
fn render(filter: Option<TextureFilter>) -> Vec<u8> {
    let mut r = SoftRenderer::new(64, 16);
    if let Some(filter) = filter {
        r.set_texture_filter(filter);
    }
    let quad = r.add_mesh(&primitives::quad(1.0), "quad");
    let tex = r.add_texture(&[0, 0, 0, 255, 255, 255, 255, 255], 2, 1, "bw");
    assert_eq!(tex, TextureId(1));
    let mut list = RenderList::default();
    list.ui_items.push(DrawItem::new(
        quad,
        tex,
        Mat4::from_translation(Vec3::new(32.0, 8.0, 0.0))
            * Mat4::from_scale(Vec3::new(64.0, -16.0, 1.0)),
        Color::WHITE,
    ));
    r.render(&list).unwrap();
    r.rgba8()
}

fn reds(rgba: &[u8]) -> Vec<u8> {
    // Middle row.
    rgba.chunks_exact(4)
        .skip(64 * 8)
        .take(64)
        .map(|p| p[0])
        .collect()
}

#[test]
fn nearest_is_the_default_and_keeps_hard_texels() {
    let row = reds(&render(None));
    assert!(row.iter().all(|&r| r == 0 || r == 255), "{row:?}");
    assert_eq!(row, reds(&render(Some(TextureFilter::Nearest))));
    assert_eq!(
        SoftRenderer::new(1, 1).texture_filter(),
        TextureFilter::Nearest
    );
}

#[test]
fn linear_blends_between_texels() {
    let row = reds(&render(Some(TextureFilter::Linear)));
    let between = row.iter().filter(|&&r| r > 10 && r < 245).count();
    assert!(
        between > 16,
        "expected a gradient in the middle, got {row:?}"
    );
    // Darkest at the black texel's centre, brightest at the white one's (blending happens in
    // linear light, so the sRGB values near black rise quickly). The edges wrap around, as
    // the GPU sampler's Repeat does.
    let min = *row.iter().min().unwrap();
    let max = *row.iter().max().unwrap();
    assert!(row[15] == min || row[16] == min, "{row:?}");
    assert!(row[47] == max || row[48] == max, "{row:?}");
    assert!(min < 40 && max > 245, "{row:?}");
    // Monotone from the black centre to the white centre.
    assert!(row[16..48].windows(2).all(|w| w[0] <= w[1]), "{row:?}");
}
