//! Skärmens matris mot citro3d:s `Mtx_OrthoTilt`, den som 3DS-program ritar 2D med.

use ymer_core::Vec3;
use ymer_pica::screen::Screen;

#[test]
fn pixels_land_where_citro3ds_tilted_ortho_puts_them() {
    for screen in [Screen::Top, Screen::Bottom] {
        let (w, h) = screen.size();
        let (w, h) = (w as f32, h as f32);
        for (x, y) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w * 0.25, h * 0.75)] {
            let p = screen.ortho().project_point3(Vec3::new(x, y, 0.0));
            // Mtx_OrthoTilt(0, w, h, 0): clip.x = uppåt på skärmen, clip.y = åt vänster.
            assert!((p.x - (1.0 - 2.0 * y / h)).abs() < 1e-5, "{p}");
            assert!((p.y - (1.0 - 2.0 * x / w)).abs() < 1e-5, "{p}");
            assert!(
                (-1.0..=0.0).contains(&p.z),
                "innanför PICA:s klippvolym: {p}"
            );
        }
    }
}
