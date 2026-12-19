//! E-34: the pixel perfect camera mode (`Camera::pixels_per_unit`, `Camera::scale_mode`).
//!
//! The design view is `ortho_height * pixels_per_unit` pixels high (here 33.75 * 16 = 540);
//! its width follows the window. Integer mode: the largest whole factor N >= 1 that fits the
//! design height in the window, else the fraction that fits it; the rest is letterbox.
//! Fit mode: the fraction that fills the window's height.

use ymer_core::{Camera, Mat4, PixelView, SCALE_FIT, SCALE_INTEGER, Vec3};

fn camera(mode: u32) -> Camera {
    Camera {
        orthographic: true,
        ortho_height: 33.75,
        pixels_per_unit: 16,
        scale_mode: mode,
        z_near: 0.1,
        z_far: 100.0,
        ..Camera::default()
    }
}

fn view(mode: u32, w: u32, h: u32) -> PixelView {
    camera(mode).pixel_view(w, h).expect("pixel mode is on")
}

#[test]
fn integer_mode_picks_the_largest_whole_factor_and_letterboxes_the_rest() {
    // (window, scale, game area x, y, w, h)
    let cases = [
        ((960, 540), 1.0, [0, 0, 960, 540]),
        ((1280, 720), 1.0, [0, 90, 1280, 540]),
        ((1920, 1080), 2.0, [0, 0, 1920, 1080]),
        ((3840, 2160), 4.0, [0, 0, 3840, 2160]),
        ((1000, 600), 1.0, [0, 30, 1000, 540]),
        ((2000, 1700), 3.0, [0, 40, 2000, 1620]),
    ];
    for ((w, h), scale, area) in cases {
        let v = view(SCALE_INTEGER, w, h);
        assert_eq!(v.scale, scale, "{w}x{h}");
        assert_eq!(v.pixels_per_world_unit, 16.0 * scale, "{w}x{h}");
        assert_eq!(v.area, area, "{w}x{h}");
    }
}

#[test]
fn a_window_smaller_than_the_design_view_falls_back_to_the_fraction_that_fits() {
    for mode in [SCALE_INTEGER, SCALE_FIT] {
        let v = view(mode, 640, 360);
        assert!((v.scale - 2.0 / 3.0).abs() < 1e-6, "{}", v.scale);
        // The whole design height is in the window: nothing of the game is cut away.
        assert_eq!(v.area, [0, 0, 640, 360]);
        let visible_height = v.area[3] as f32 / v.pixels_per_world_unit;
        assert!(visible_height >= 33.75 - 1e-3, "{visible_height}");
    }
}

#[test]
fn fit_mode_fills_the_window() {
    for (w, h) in [
        (960, 540),
        (1280, 720),
        (1920, 1080),
        (3840, 2160),
        (1000, 600),
    ] {
        let v = view(SCALE_FIT, w, h);
        assert!((v.scale - h as f32 / 540.0).abs() < 1e-6, "{w}x{h}");
        assert_eq!(v.area, [0, 0, w, h], "no letterbox in fit mode");
    }
}

#[test]
fn the_mode_is_off_with_zero_pixels_per_unit_or_a_perspective_camera() {
    let mut off = camera(SCALE_INTEGER);
    off.pixels_per_unit = 0;
    assert_eq!(off.pixel_view(1000, 600), None);
    let mut persp = camera(SCALE_INTEGER);
    persp.orthographic = false;
    assert_eq!(persp.pixel_view(1000, 600), None);

    // Off: the same matrix as before E-34.
    let world = Mat4::from_translation(Vec3::new(1.3, -2.7, 10.0));
    assert_eq!(
        off.view_projection(world, 1000.0, 600.0),
        off.projection(1000.0 / 600.0) * world.inverse()
    );
}

/// Where world point `p` lands, in window pixels (origin top left, y down).
fn to_pixel(view_proj: Mat4, w: f32, h: f32, p: Vec3) -> (f32, f32) {
    let ndc = view_proj.project_point3(p);
    ((ndc.x + 1.0) * 0.5 * w, (1.0 - ndc.y) * 0.5 * h)
}

#[test]
fn whole_design_pixels_land_on_whole_screen_pixels_in_integer_mode() {
    for (w, h) in [
        (1000, 600),
        (1001, 601),
        (1920, 1080),
        (1280, 720),
        (3840, 2160),
    ] {
        let cam = camera(SCALE_INTEGER);
        let n = cam.pixel_view(w, h).unwrap().scale;
        // A camera between pixels: snapped, so every design pixel edge is a screen pixel edge.
        let world = Mat4::from_translation(Vec3::new(0.5 + 0.013, -0.27, 10.0));
        let vp = cam.view_projection(world, w as f32, h as f32);
        for (x, y) in [(0.0, 0.0), (1.0, 1.0), (-3.0625, 2.5), (5.5, -4.25)] {
            let (px, py) = to_pixel(vp, w as f32, h as f32, Vec3::new(x, y, 0.0));
            assert!(
                (px - px.round()).abs() < 1e-3 && (py - py.round()).abs() < 1e-3,
                "{w}x{h}: ({x}, {y}) lands on ({px}, {py})"
            );
        }
        // One world unit is exactly 16 * N screen pixels.
        let (a, _) = to_pixel(vp, w as f32, h as f32, Vec3::ZERO);
        let (b, _) = to_pixel(vp, w as f32, h as f32, Vec3::X);
        assert!((b - a - 16.0 * n).abs() < 1e-3, "{w}x{h}: {}", b - a);
    }
}

#[test]
fn the_camera_snaps_to_whole_screen_pixels() {
    let cam = camera(SCALE_INTEGER);
    let (w, h) = (1000.0, 600.0);
    // 0.5 + 0.02 units = 8.32 px: snaps to 8 px, the same picture as a camera at exactly 0.5.
    let snapped = cam.view_projection(Mat4::from_translation(Vec3::new(0.5, 0.0, 10.0)), w, h);
    let between = cam.view_projection(Mat4::from_translation(Vec3::new(0.52, 0.0, 10.0)), w, h);
    assert!(snapped.abs_diff_eq(between, 1e-6));
    // Fit mode snaps too: to the screen pixels of its own fraction.
    let cam = camera(SCALE_FIT);
    let (w, h) = (1280.0, 720.0); // 21.33 px per unit
    let vp = cam.view_projection(Mat4::from_translation(Vec3::new(0.51, 0.13, 10.0)), w, h);
    let (px, py) = to_pixel(vp, w, h, Vec3::ZERO);
    assert!(
        (px - px.round()).abs() < 1e-3 && (py - py.round()).abs() < 1e-3,
        "{px} {py}"
    );
}
