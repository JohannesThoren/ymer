//! Minsta möjliga spel för att bevisa webbygget: en animerad sprite.
//! Allt genereras i kod, så inga filer behöver läsas (webben har ingen disk).

use bevy_ecs::prelude::*;
use ymer_core::{Camera, EntityName, GlobalTransform, Sprite, SpriteAnimation, Transform};

/// Antal rutor i spritesheetet (en rad).
pub const HERO_COLUMNS: u32 = 4;
const CELL: u32 = 16;

/// Spritesheet som RGBA-bytes: fyra rutor med olika färg och en ljus ruta
/// som flyttar sig, så att animationen syns tydligt. Returnerar (bytes, bredd, höjd).
pub fn hero_texture_rgba() -> (Vec<u8>, u32, u32) {
    let width = CELL * HERO_COLUMNS;
    let height = CELL;
    let colors: [[u8; 3]; 4] = [
        [230, 80, 80],
        [230, 190, 60],
        [80, 200, 120],
        [80, 140, 235],
    ];
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    for y in 0..height {
        for x in 0..width {
            let cell = x / CELL;
            let local_x = x % CELL;
            let [r, g, b] = colors[cell as usize];
            // Ljus fläck som vandrar åt höger för varje ruta.
            let spot = local_x / 4 == cell && y / 4 == 1;
            let (r, g, b) = if spot { (255, 255, 255) } else { (r, g, b) };
            let i = ((y * width + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    (rgba, width, height)
}

/// Kamera och den animerade spriten.
pub fn spawn_scene(world: &mut World) {
    world.spawn((
        EntityName::new("Camera2D"),
        Transform::from_xyz(0.0, 0.0, 10.0),
        GlobalTransform::default(),
        Camera::orthographic_2d(6.0),
    ));

    world.spawn((
        EntityName::new("Hero"),
        Transform::from_xyz(0.0, 0.0, 0.0),
        GlobalTransform::default(),
        Sprite::new("hero", 2.0, 2.0).with_grid(HERO_COLUMNS, 1),
        SpriteAnimation {
            fps: 4.0,
            frames: HERO_COLUMNS,
            playing: true,
            timer: 0.0,
        },
    ));
}
