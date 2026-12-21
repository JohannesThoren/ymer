//! E-16: ett rutlager ritar samma rutor som en sprite-entitet per ruta, underst, grupperade per
//! textur och bara de som syns.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use ymer_core::{
    Camera, GlobalTransform, Mat4, Quat, Sprite, TextureId, TileLayer, Transform, Vec3,
    propagate_transforms,
};
use ymer_game::game_runtime::codec;
use ymer_game::render::{build_render_list_sized, build_render_list_with_view};
use ymer_gfx::{Assets, DrawItem};

const NAMES: [&str; 2] = ["floor.png", "wall.png"];

fn assets() -> Assets {
    let mut a = Assets::default();
    for (i, n) in NAMES.iter().enumerate() {
        a.register_texture(*n, TextureId(i as u32 + 1));
    }
    a
}

/// 5 x 4 rutor: vägg runt om, golv inuti, och ett hål.
fn layer() -> TileLayer {
    let mut cells = Vec::new();
    for row in 0..4 {
        for col in 0..5 {
            let edge = row == 0 || row == 3 || col == 0 || col == 4;
            cells.push(if (col, row) == (2, 1) {
                0
            } else if edge {
                2
            } else {
                1
            });
        }
    }
    TileLayer {
        columns: 5,
        rows: 4,
        textures: NAMES.map(String::from).to_vec(),
        cells,
    }
}

fn camera(at: Vec3, height: f32) -> impl Bundle {
    (
        Transform::from_xyz(at.x, at.y, at.z),
        GlobalTransform::default(),
        Camera {
            orthographic: true,
            ortho_height: height,
            ..Default::default()
        },
    )
}

/// Rutorna som en sprite per ruta, som barn till `root`.
fn spawn_sprites(world: &mut World, root: Transform, layer: &TileLayer) {
    let root = world.spawn((root, GlobalTransform::default())).id();
    for row in 0..layer.rows {
        for col in 0..layer.columns {
            let cell = layer.cells[(row * layer.columns + col) as usize];
            if cell == 0 {
                continue;
            }
            let x = col as f32 - (layer.columns as f32 - 1.0) / 2.0;
            let y = (layer.rows as f32 - 1.0) / 2.0 - row as f32;
            world.spawn((
                Transform::from_xyz(x, y, 0.0),
                GlobalTransform::default(),
                Sprite::new(layer.textures[cell as usize - 1].clone(), 1.0, 1.0),
                ChildOf(root),
            ));
        }
    }
}

fn sprite_items(world: &mut World) -> Vec<DrawItem> {
    world.run_system_once(propagate_transforms).unwrap();
    build_render_list_sized(world, 400, 240, &assets()).sprite_items
}

/// Ordnade på texturen och platsen, så att två listor går att jämföra ruta för ruta.
fn sorted(mut items: Vec<DrawItem>) -> Vec<DrawItem> {
    items.sort_by(|a, b| {
        let key = |i: &DrawItem| {
            [
                i.texture.0 as f32,
                i.transform.w_axis.x,
                i.transform.w_axis.y,
            ]
        };
        key(a).partial_cmp(&key(b)).unwrap()
    });
    items
}

fn assert_same(a: &[DrawItem], b: &[DrawItem]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(
            (a.mesh, a.texture, a.color, a.uv_transform),
            (b.mesh, b.texture, b.color, b.uv_transform)
        );
        assert!(a.transform.abs_diff_eq(b.transform, 1e-5), "{a:?}\n{b:?}");
    }
}

#[test]
fn a_layer_draws_the_same_tiles_as_one_sprite_per_tile() {
    let turned = Transform {
        translation: Vec3::new(1.0, -2.0, 0.0),
        rotation: Quat::from_rotation_z(0.4),
        scale: Vec3::new(2.0, 1.5, 1.0),
    };
    for root in [Transform::from_xyz(21.0, 13.0, -0.5), turned] {
        let eye = camera(root.translation + Vec3::new(0.0, 0.0, 10.0), 30.0);
        let mut one = World::new();
        one.spawn(eye);
        spawn_sprites(&mut one, root, &layer());
        let mut many = World::new();
        many.spawn(camera(root.translation + Vec3::new(0.0, 0.0, 10.0), 30.0));
        many.spawn((root, GlobalTransform::default(), layer()));
        let (sprites, tiles) = (sprite_items(&mut one), sprite_items(&mut many));
        assert_eq!(tiles.len(), 19, "20 rutor varav en tom");
        assert_same(&sorted(sprites), &sorted(tiles));
    }
}

#[test]
fn tiles_come_first_and_each_texture_in_one_run() {
    let mut world = World::new();
    world.spawn(camera(Vec3::new(0.0, 0.0, 10.0), 30.0));
    // Långt från kamerans mitt: i avståndsordning skulle den hamna före rutorna i mitten.
    world.spawn((
        Transform::from_xyz(2.0, 1.0, 0.2),
        GlobalTransform::default(),
        Sprite::new("monster.png", 1.0, 1.0),
    ));
    for x in [0.0, 5.0] {
        world.spawn((
            Transform::from_xyz(x, 0.0, 0.0),
            GlobalTransform::default(),
            layer(),
        ));
    }
    let items = sprite_items(&mut world);
    assert_eq!(items.len(), 39);
    assert_eq!(items[38].texture, TextureId(0), "spriten ritas sist");
    let runs = items[..38]
        .windows(2)
        .filter(|w| w[0].texture != w[1].texture)
        .count()
        + 1;
    assert_eq!(runs, 2, "två lager, två texturer, två ritanrop");
}

#[test]
fn layers_at_different_depths_are_drawn_from_the_back() {
    let mut world = World::new();
    world.spawn(camera(Vec3::new(0.0, 0.0, 10.0), 30.0));
    for z in [0.5, -0.5] {
        world.spawn((
            Transform::from_xyz(0.0, 0.0, z),
            GlobalTransform::default(),
            layer(),
        ));
    }
    let z: Vec<f32> = sprite_items(&mut world)
        .iter()
        .map(|i| i.transform.w_axis.z)
        .collect();
    assert!(z.is_sorted(), "{z:?}");
}

#[test]
fn only_tiles_in_view_are_listed() {
    let big = TileLayer {
        columns: 32,
        rows: 16,
        textures: vec![NAMES[0].into()],
        cells: vec![1; 512],
    };
    let mut world = World::new();
    // 400 x 240 med höjden 6: vyn är 10 x 6 rutor.
    world.spawn(camera(Vec3::new(0.0, 0.0, 10.0), 6.0));
    world.spawn((Transform::default(), GlobalTransform::default(), big));
    let items = sprite_items(&mut world);
    assert!((60..=11 * 7).contains(&items.len()), "{}", items.len());
    for i in &items {
        assert!(i.transform.w_axis.x.abs() <= 6.0 && i.transform.w_axis.y.abs() <= 4.0);
    }
    // Ett lager helt utanför bilden ger inget.
    let mut q = world.query_filtered::<&mut Transform, With<TileLayer>>();
    q.single_mut(&mut world).unwrap().translation.x = 100.0;
    assert!(sprite_items(&mut world).is_empty());
    // En vy som inte går att invertera (ingen kamera) klipper inget.
    let list =
        build_render_list_with_view(&mut world, 1.0, &assets(), Some((Mat4::ZERO, Vec3::ZERO)));
    assert_eq!(list.sprite_items.len(), 512);
}

#[test]
fn the_column_layout_round_trips_and_is_checked() {
    let tiles = layer();
    let mut bytes = Vec::new();
    let mut ids = |name: &str| NAMES.iter().position(|n| *n == name).unwrap() as u32 + 1;
    codec::encode_tile_layer(&tiles, &mut ids, &mut bytes).unwrap();
    assert_eq!(bytes.len(), 584);
    let names = |id: u32| -> anyhow::Result<String> {
        Ok(match id {
            0 => String::new(),
            i => NAMES[i as usize - 1].to_string(),
        })
    };
    assert_eq!(codec::decode_tile_layer(&bytes, &names).unwrap(), tiles);
    // Fler rutor än vad som ryms, eller en ruta med ett bildnummer som inte finns, är fel.
    let mut big = bytes.clone();
    big[0] = 200;
    assert!(codec::decode_tile_layer(&big, &names).is_err());
    let mut unknown = bytes.clone();
    unknown[72] = 17;
    assert!(codec::decode_tile_layer(&unknown, &names).is_err());
}
