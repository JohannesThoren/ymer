//! Spritebunten: samma lista som mjukvarurenderaren ritar ska ge samma bild när den går genom
//! texturark, brickläggning, buntning och en efterlikning av PICA:s texturläsning.

use ymer_core::{Color, Mat4, MeshId, TextureId, Vec3};
use ymer_gfx::{Backend, DrawItem, RenderList, primitives};
use ymer_pica::soft::SoftGpu;
use ymer_pica::sprites::{MAX_VERTICES, Sprites};
use ymer_render_soft::{SoftRenderer, TextureFilter};

const W: u32 = 80;
const H: u32 = 48;

/// En bild där varje texel är sin egen, så att en spegelvänd eller förskjuten bild syns.
fn picture(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let a = if alpha && (x + y) % 3 == 0 { 0 } else { 255 };
            [(x * 255 / w) as u8, (y * 255 / h) as u8, 90, a]
        })
        .collect()
}

struct Loaded {
    quad: MeshId,
    white: TextureId,
    square: TextureId,
    wide: TextureId,
}

fn load(b: &mut impl Backend) -> Loaded {
    Loaded {
        white: b.add_texture(&[255; 8 * 8 * 4], 8, 8, "vit"),
        quad: b.add_mesh(&primitives::quad(1.0), "quad"),
        square: b.add_texture(&picture(20, 20, true), 20, 20, "ruta"),
        wide: b.add_texture(&picture(24, 16, false), 24, 16, "bred"),
    }
}

/// En skärmruta som UI:t ritar den (höjden negativ, som `UiBackend`).
fn ui(l: &Loaded, texture: TextureId, [x, y, w, h]: [f32; 4], color: Color) -> DrawItem {
    let t = Mat4::from_translation(Vec3::new(x + w / 2.0, y + h / 2.0, 0.0))
        * Mat4::from_scale(Vec3::new(w, -h, 1.0));
    DrawItem::new(l.quad, texture, t, color)
}

/// En sprite i världen; en enhet är 20 pixlar.
fn sprite(l: &Loaded, texture: TextureId, x: f32, y: f32, w: f32, h: f32) -> DrawItem {
    let t = Mat4::from_translation(Vec3::new(x, y, 0.0)) * Mat4::from_scale(Vec3::new(w, h, 1.0));
    DrawItem::new(l.quad, texture, t, Color::WHITE)
}

fn list(l: &Loaded) -> RenderList {
    let mut list = RenderList {
        view_proj: Mat4::from_scale(Vec3::new(40.0 / W as f32, 40.0 / H as f32, 1.0)),
        clear_color: Color::rgb(0.1, 0.2, 0.05),
        ..Default::default()
    };
    list.sprite_items = vec![
        sprite(l, l.wide, 0.0, 0.0, 1.2, 0.8),
        sprite(l, l.square, -1.0, 0.2, 1.0, 1.0),
        // Halvvägs utanför.
        sprite(l, l.square, 2.0, 1.2, 1.0, 1.0),
    ];
    // En ruta ur ett ark, och en spegelvänd.
    let mut part = sprite(l, l.wide, 1.0, -0.8, 0.6, 0.4);
    part.uv_transform = [0.5, 0.5, 0.5, 0.5];
    let mut flipped = sprite(l, l.wide, -1.0, -0.8, 1.2, 0.8);
    flipped.uv_transform = [1.0, 0.0, -1.0, 1.0];
    list.sprite_items.extend([part, flipped]);
    list.ui_items = vec![
        ui(l, l.white, [2.0, 3.0, 11.0, 5.0], Color::rgb(0.5, 0.0, 1.0)),
        ui(l, l.square, [58.0, 26.0, 20.0, 20.0], Color::WHITE),
    ];
    list
}

fn soft(list: impl Fn(&Loaded) -> RenderList) -> Vec<u8> {
    let mut r = SoftRenderer::new(W, H);
    r.set_texture_filter(TextureFilter::Nearest);
    let l = load(&mut r);
    r.render(&list(&l)).unwrap();
    r.rgba8()
}

fn pica(list: impl Fn(&Loaded) -> RenderList) -> Vec<u8> {
    let mut sprites = Sprites::default();
    let l = load(&mut sprites);
    let mut gpu = SoftGpu::default();
    sprites.upload(|page, w, h, tiled| gpu.upload(page, w, h, tiled));
    let list = list(&l);
    gpu.draw(&sprites.batch(&list, W, H), W, H, list.clear_color)
}

/// Pixlar som skiljer mer än `tolerance` i någon kanal.
fn differing(a: &[u8], b: &[u8], tolerance: u8) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(p, q)| {
            p[..3]
                .iter()
                .zip(&q[..3])
                .any(|(x, y)| x.abs_diff(*y) > tolerance)
        })
        .count()
}

#[test]
fn the_batch_draws_the_same_picture_as_the_software_renderer() {
    let (a, b) = (soft(list), pica(list));
    // Två steg i 255: vertexfärgen är 8 bitar i sRGB, mjukvarurenderaren räknar linjärt.
    assert_eq!(differing(&a, &b, 2), 0);
    assert!(a.chunks(4).any(|p| p != &a[..4]));
}

#[test]
fn the_world_is_cut_to_the_scissor_and_the_ui_is_not() {
    let cut = |l: &Loaded| {
        let mut list = list(l);
        list.scissor = Some([10, 8, 50, 30]);
        list
    };
    assert_eq!(differing(&soft(cut), &pica(cut), 2), 0);
    assert!(differing(&pica(cut), &pica(list), 2) > 50);
}

#[test]
fn small_pictures_share_one_page_and_one_draw_call() {
    let mut s = Sprites::default();
    let l = load(&mut s);
    let batch = s.batch(&list(&l), W, H);
    assert_eq!(batch.runs.len(), 1, "{:?}", batch.runs);
    assert_eq!(batch.runs[0].count, 7 * 6);
    assert_eq!(batch.vertices.len(), 7 * 6);

    // En stor bild (glyfatlasen) får en egen sida, och ordningen i listan behålls.
    let atlas = s.add_texture(&vec![255; 256 * 256 * 4], 256, 256, "atlas");
    let mut two = list(&l);
    two.ui_items
        .insert(1, ui(&l, atlas, [0.0, 0.0, 9.0, 9.0], Color::WHITE));
    let runs: Vec<usize> = s.batch(&two, W, H).runs.iter().map(|r| r.page).collect();
    assert_eq!(runs.len(), 3);
    assert_eq!((runs[0], runs[1] != runs[0]), (runs[2], true));
}

#[test]
fn an_updated_texture_is_uploaded_again_and_only_its_page() {
    let mut s = Sprites::default();
    let l = load(&mut s);
    let atlas = s.add_texture(&vec![0; 256 * 256 * 4], 256, 256, "atlas");
    let mut pages = Vec::new();
    s.upload(|p, _, _, _| pages.push(p));
    assert_eq!(pages.len(), 2);
    pages.clear();
    s.upload(|p, _, _, _| pages.push(p));
    assert!(pages.is_empty(), "inget ändrat");
    assert!(s.update_texture(atlas, &vec![9; 256 * 256 * 4], 256, 256));
    assert!(!s.update_texture(atlas, &[0; 4], 1, 1), "andra mått");
    s.upload(|p, _, _, _| pages.push(p));
    assert_eq!(pages.len(), 1);
    assert_ne!(l.square, atlas);
}

#[test]
fn odd_sizes_are_padded_to_powers_of_two_and_too_big_ones_are_refused() {
    let mut s = Sprites::default();
    let l = load(&mut s);
    let big = s.add_texture(&picture(300, 140, false), 300, 140, "stor");
    let mut sizes = Vec::new();
    s.upload(|_, w, h, tiled| sizes.push((w, h, tiled.len())));
    assert_eq!(sizes[1], (512, 256, 512 * 256 * 4));
    assert!(
        sizes
            .iter()
            .all(|&(w, h, _)| ymer_pica::check_size(w, h).is_ok())
    );
    assert_eq!(s.texture_bytes(), sizes.iter().map(|s| s.2).sum::<usize>());
    // Ett id ges alltid (backendens kontrakt), men en för stor bild ritas vit och loggas.
    let refused = s.add_texture(&vec![1; 1025 * 8 * 4], 1025, 8, "för stor");
    assert_ne!(refused, big);
    let one = |t| RenderList {
        ui_items: vec![ui(&l, t, [0.0, 0.0, 8.0, 8.0], Color::WHITE)],
        ..Default::default()
    };
    assert_eq!(
        s.batch(&one(refused), W, H).vertices[0].uv,
        s.batch(&one(l.white), W, H).vertices[0].uv
    );
}

#[test]
fn a_batch_never_outgrows_the_hardware() {
    let mut s = Sprites::default();
    let l = load(&mut s);
    let list = RenderList {
        ui_items: vec![ui(&l, l.white, [0.0, 0.0, 8.0, 8.0], Color::WHITE); 12_000],
        ..Default::default()
    };
    let batch = s.batch(&list, W, H);
    assert!(batch.vertices.len() <= MAX_VERTICES);
    assert_eq!(batch.dropped, 12_000 - batch.vertices.len() / 6);
}

#[test]
fn the_world_and_the_ui_batch_separately_and_append_to_the_whole_one() {
    let mut sprites = Sprites::default();
    let l = load(&mut sprites);
    let list = list(&l);
    let whole = sprites.batch(&list, W, H);
    let mut parts = sprites.batch_world(&list, W, H);
    let ui = sprites.batch_ui(&list.ui_items, W, H);
    assert!(!parts.vertices.is_empty() && !ui.vertices.is_empty());
    parts.append(&ui);
    assert_eq!(parts.vertices, whole.vertices);
    assert_eq!(parts.runs, whole.runs);
    assert_eq!(parts.dropped, whole.dropped);
}

/// Utan perspektiv räknar `Sprites` hörnen med två rader och ingen division; svaret ska vara
/// det matrisen ger.
#[test]
fn the_flat_fast_path_gives_the_corners_the_matrix_gives() {
    let mut sprites = Sprites::default();
    let l = load(&mut sprites);
    // En kamera med flytt, skalning och w = 2 (som en ortogonal projektion kan få).
    let view_proj = Mat4::from_cols_array_2d(&[
        [0.05, 0.0, 0.0, 0.0],
        [0.0, 0.08, 0.0, 0.0],
        [0.0, 0.0, 0.5, 0.0],
        [-0.1, 0.2, 0.0, 2.0],
    ]);
    let mut list = RenderList {
        view_proj,
        ..Default::default()
    };
    list.sprite_items = vec![
        sprite(&l, l.wide, 3.0, -2.0, 4.0, 2.0),
        sprite(&l, l.square, -5.0, 1.0, 1.5, 3.0),
    ];
    let batch = sprites.batch_world(&list, W, H);
    assert_eq!(batch.dropped, 0);
    assert_eq!(batch.vertices.len(), 12);
    let to_pixels = Mat4::from_cols_array_2d(&[
        [W as f32 / 2.0, 0.0, 0.0, 0.0],
        [0.0, H as f32 / -2.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [W as f32 / 2.0, H as f32 / 2.0, 0.0, 1.0],
    ]);
    let m = to_pixels * view_proj;
    for (i, item) in list.sprite_items.iter().enumerate() {
        let t = item.transform;
        let corner = |sx: f32, sy: f32| {
            let c = m * (t.w_axis + t.x_axis * sx * 0.5 + t.y_axis * sy * 0.5);
            [c.x / c.w, c.y / c.w]
        };
        // Hörnen i ritordning: (0,0) (1,0) (1,1) (0,0) (1,1) (0,1), med v = 0 uppåt.
        let expected = [
            corner(-1.0, 1.0),
            corner(1.0, 1.0),
            corner(1.0, -1.0),
            corner(-1.0, 1.0),
            corner(1.0, -1.0),
            corner(-1.0, -1.0),
        ];
        for (got, want) in batch.vertices[i * 6..i * 6 + 6].iter().zip(expected) {
            assert!(
                (got.position[0] - want[0]).abs() < 1e-3
                    && (got.position[1] - want[1]).abs() < 1e-3,
                "{:?} mot {want:?}",
                got.position
            );
        }
    }
}

/// Den raka vägen (2D-kamera, ruta utan vridning) ska ge samma hörn och uv som den allmänna vägen,
/// också för rutor som skärs av kanten eller `scissor`. Allmänna vägen tvingas fram av en
/// försumbar vridning i kameran.
#[test]
fn the_aligned_fast_path_agrees_with_the_general_flat_path() {
    let mut sprites = Sprites::default();
    let l = load(&mut sprites);
    let mut items = Vec::new();
    // Rutor in, halvvägs ut, helt ut, spegelvända och med uv ur ett ark.
    for (i, (x, y)) in [
        (0.0, 0.0),
        (1.9, 0.3),
        (-2.1, -0.2),
        (0.2, 1.4),
        (0.1, -1.5),
        (9.0, 9.0),
        (-9.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut it = sprite(
            &l,
            [l.square, l.wide][i % 2],
            x,
            y,
            1.0 + i as f32 * 0.15,
            0.9,
        );
        if i % 3 == 0 {
            it.uv_transform = [1.0, 0.0, -1.0, 1.0];
        }
        if i == 4 {
            it.transform.y_axis.y = -it.transform.y_axis.y;
        }
        items.push(it);
    }
    for scissor in [None, Some([10, 8, 50, 30])] {
        let build = |tilt: f32| {
            let mut list = RenderList {
                view_proj: Mat4::from_cols_array_2d(&[
                    [40.0 / W as f32, tilt, 0.0, 0.0],
                    [0.0, 40.0 / H as f32, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.05, -0.02, 0.0, 1.0],
                ]),
                scissor,
                ..Default::default()
            };
            list.sprite_items = items.clone();
            sprites.batch_world(&list, W, H)
        };
        let (fast, general) = (build(0.0), build(1.0e-9));
        assert_eq!(fast.vertices.len(), general.vertices.len());
        assert!(fast.vertices.len() >= 2 * 6, "{}", fast.vertices.len());
        for (a, b) in fast.vertices.iter().zip(&general.vertices) {
            let close = |p: [f32; 2], q: [f32; 2]| {
                (p[0] - q[0]).abs() < 1e-3 && (p[1] - q[1]).abs() < 1e-5 + 1e-3
            };
            assert!(close(a.position, b.position), "{a:?} mot {b:?}");
            assert!(close(a.uv, b.uv), "{a:?} mot {b:?}");
        }
        assert_eq!(fast.runs, general.runs);
    }
}
