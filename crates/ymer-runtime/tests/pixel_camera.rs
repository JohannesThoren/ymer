//! E-34: the pixel perfect camera mode, drawn by the software renderer (`render_image`, the
//! same `RenderList` as the window). Design view: `ortho_height` 33.75 * 16 px per unit = 540
//! px high. A 1 x 1 unit sprite with a 16 x 16 texture whose every texel has its own colour
//! shows exactly where each texel lands; a huge white sprite behind it shows the game area.

use std::collections::HashMap;
use std::sync::Arc;

use ymer_core::AssetSource;
use ymer_runtime::game_runtime::GameRuntime;

#[derive(Default)]
struct MemSource(HashMap<String, Vec<u8>>);

impl AssetSource for MemSource {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
        self.0
            .keys()
            .filter(|k| k.starts_with(prefix) && k.ends_with(extension))
            .cloned()
            .collect()
    }
}

/// Texel (x, y) of the 16 x 16 test texture.
fn texel(x: u32, y: u32) -> [u8; 4] {
    [(x * 16 + 8) as u8, (y * 16 + 8) as u8, 40, 255]
}

fn texture_png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba(texel(x, y)));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A module without systems.
fn idle_module() -> Vec<u8> {
    let json = r#"{"components":[],"systems":[]}"#;
    let esc: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
    format!(
        r#"(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "{esc}")
  (func (export "ymer_abi_version") (result i32) (i32.const 1))
  (func (export "alloc") (param i32) (result i32) (i32.const 4096))
  (func (export "dealloc") (param i32 i32))
  (func (export "ymer_describe") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const {len})))
  (func (export "ymer_run_system") (param i32 f32 i32 i32) (result i64) (i64.const 0)))"#,
        len = json.len()
    )
    .into_bytes()
}

const BLACK: [u8; 4] = [0, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// A camera at (`cx`, `cy`), the texture sprite (1 x 1 unit) centred on (2.5, 1.5), so its
/// corners are whole units, and a white 1000 x 1000 sprite behind everything.
fn runtime(ppu: u32, mode: u32, cx: f32, cy: f32) -> GameRuntime {
    let scene = format!(
        r#"(entities: [
  (id: 1, components: {{"Camera": (fov_y_radians: 1.0, z_near: 0.1, z_far: 100.0, orthographic: true,
      ortho_height: 33.75, pixels_per_unit: {ppu}, scale_mode: {mode}),
    "Transform": (translation: ({cx}, {cy}, 10.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))}}),
  (id: 2, components: {{"Sprite": (size: (1000.0, 1000.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0)),
    "Transform": (translation: (0.0, 0.0, -1.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))}}),
  (id: 3, components: {{"Sprite": (texture: "t.png", size: (1.0, 1.0), color: (r: 1.0, g: 1.0, b: 1.0, a: 1.0)),
    "Transform": (translation: (2.5, 1.5, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))}}),
])"#
    );
    let mut files = HashMap::new();
    files.insert(
        "game.ron".to_string(),
        br#"GameManifest(format: 1, name: "Px", module: "game.wasm", start_scene: "s.scene", texture_filter: Nearest,
            clear_color: (r: 0.0, g: 0.0, b: 0.0, a: 1.0))"#
            .to_vec(),
    );
    files.insert("s.scene".to_string(), scene.into_bytes());
    files.insert("game.wasm".to_string(), idle_module());
    files.insert("t.png".to_string(), texture_png());
    GameRuntime::load(Arc::new(MemSource(files))).unwrap()
}

/// The texture sprite's top left pixel and its size in screen pixels: found by its colours,
/// not computed, so a sprite between pixels shows up as a mismatch below.
fn sprite_box(img: &image::RgbaImage) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[2] == 40 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    assert!(x0 < x1, "the sprite is not in the picture");
    (x0, y0, x1 - x0, y1 - y0)
}

/// Every pixel of the sprite shows the texel it should at a whole scale `n`: texel
/// `(px - x0) / n`, so each texel covers exactly n x n screen pixels.
fn assert_whole_texels(img: &image::RgbaImage, n: u32) {
    let (x0, y0, w, h) = sprite_box(img);
    assert_eq!(
        (w, h),
        (16 * n, 16 * n),
        "one unit is 16 * {n} screen pixels"
    );
    for y in 0..h {
        for x in 0..w {
            let got = img.get_pixel(x0 + x, y0 + y).0;
            assert_eq!(got, texel(x / n, y / n), "pixel ({}, {})", x0 + x, y0 + y);
        }
    }
}

/// The expected top left pixel of the sprite: the window's centre pixel edge is the snapped
/// camera, and the sprite's top left corner is at (2, 2) world units.
fn expected_corner(w: u32, h: u32, k: f32, cx: f32, cy: f32) -> (u32, u32) {
    let (sx, sy) = ((cx * k).round(), (cy * k).round());
    let x = (w / 2) as f32 + 2.0 * k - sx;
    let y = (h / 2) as f32 - (2.0 * k - sy);
    (x as u32, y as u32)
}

#[test]
fn integer_mode_draws_whole_texels_at_whole_pixels_in_windows_other_than_1280x720() {
    // (window, N, game area rows)
    let cases = [
        ((960, 540), 1, 0..540),
        ((1000, 600), 1, 30..570),
        ((1001, 601), 1, 30..570),
        ((1280, 720), 1, 90..630),
        ((1920, 1080), 2, 0..1080),
        ((3840, 2160), 4, 0..2160),
    ];
    for ((w, h), n, rows) in cases {
        let mut rt = runtime(16, 0, 0.0, 0.0);
        let img = rt.render_image(w, h);
        assert_whole_texels(&img, n);
        let (x0, y0, _, _) = sprite_box(&img);
        assert_eq!(
            (x0, y0),
            expected_corner(w, h, 16.0 * n as f32, 0.0, 0.0),
            "{w}x{h}"
        );
        // Letterbox: the clear colour above and below the game area, the world inside it.
        for y in [0, h / 4, h - 1, rows.start, rows.end - 1] {
            let want = if rows.contains(&y) { WHITE } else { BLACK };
            assert_eq!(img.get_pixel(5, y).0, want, "{w}x{h}, row {y}");
        }
    }
}

#[test]
fn the_camera_snaps_a_half_unit_and_subpixel_positions_to_whole_pixels() {
    let (w, h) = (1000, 600);
    // Half a unit is 8 px: whole. 0.5 + 0.02 units is 8.32 px: the same picture after snapping.
    let mut exact = runtime(16, 0, 0.5, 0.5);
    let mut between = runtime(16, 0, 0.52, 0.49);
    let a = exact.render_image(w, h);
    let b = between.render_image(w, h);
    assert_whole_texels(&b, 1);
    assert_eq!(sprite_box(&a), sprite_box(&b));
    assert!(a.as_raw() == b.as_raw(), "the snapped picture is the same");
    let (x0, y0, _, _) = sprite_box(&b);
    assert_eq!((x0, y0), expected_corner(w, h, 16.0, 0.5, 0.5));
}

#[test]
fn a_window_smaller_than_the_design_view_shows_all_of_it() {
    for mode in [0, 1] {
        // 640 x 360: scale 2/3. The design view is 33.75 units high: a sprite whose top edge
        // is at 16.75 (just inside the top) is visible, the game area is the whole window.
        let mut rt = runtime(16, mode, 0.0, 0.0);
        let img = rt.render_image(640, 360);
        assert_eq!(img.get_pixel(5, 0).0, WHITE, "mode {mode}: no letterbox");
        assert_eq!(img.get_pixel(5, 359).0, WHITE, "mode {mode}: no letterbox");
        let (_, _, sw, sh) = sprite_box(&img);
        // 16 * 2/3 = 10.67 px per unit: 10 or 11 pixels.
        assert!(
            (10..=11).contains(&sw) && (10..=11).contains(&sh),
            "{sw}x{sh}"
        );
    }
}

#[test]
fn fit_mode_fills_the_window_and_scales_by_a_fraction() {
    let cases = [
        ((1280, 720), 21.33f32),
        ((1000, 600), 17.78),
        ((960, 540), 16.0),
        ((1920, 1080), 32.0),
        ((2560, 1440), 42.67),
    ];
    for ((w, h), unit) in cases {
        let mut rt = runtime(16, 1, 0.0, 0.0);
        let img = rt.render_image(w, h);
        assert_eq!(img.get_pixel(5, 0).0, WHITE, "{w}x{h}: no letterbox");
        assert_eq!(img.get_pixel(5, h - 1).0, WHITE, "{w}x{h}: no letterbox");
        let (_, _, sw, _) = sprite_box(&img);
        assert!(
            (sw as f32 - unit).abs() <= 1.0,
            "{w}x{h}: {sw} px, want ~{unit}"
        );
    }
    // At the design height the fraction is 1: whole texels as in integer mode.
    let mut rt = runtime(16, 1, 0.0, 0.0);
    assert_whole_texels(&rt.render_image(960, 540), 1);
}

#[test]
fn zero_pixels_per_unit_draws_as_before() {
    let (w, h) = (1000, 600);
    let mut rt = runtime(0, 0, 0.3, 0.1);
    let img = rt.render_image(w, h);
    // ortho_height 33.75 fills the height, no letterbox, no snapping: as before E-34.
    let list =
        ymer_runtime::build_render_list(rt.world_mut(), w as f32 / h as f32, &Default::default());
    let cam = ymer_runtime::active_camera(rt.world_mut()).unwrap();
    assert_eq!(
        list.view_proj,
        cam.1.projection(w as f32 / h as f32) * cam.2.0.inverse()
    );
    assert_eq!(list.scissor, None);
    assert_eq!(img.get_pixel(5, 0).0, WHITE);
    let (_, _, sw, _) = sprite_box(&img);
    assert!((sw as f32 - 600.0 / 33.75).abs() <= 1.0, "{sw}");
}
