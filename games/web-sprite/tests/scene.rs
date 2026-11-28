use std::time::Duration;

use bevy_ecs::prelude::*;
use web_sprite::{HERO_COLUMNS, hero_texture_rgba, spawn_scene};
use ymer_core::{Camera, Sprite, SpriteAnimation, Time, animate_sprites};

fn world_with_scene() -> (World, Schedule) {
    let mut world = World::new();
    world.insert_resource(Time::new());
    spawn_scene(&mut world);

    let mut schedule = Schedule::default();
    schedule.add_systems(animate_sprites);
    (world, schedule)
}

#[test]
fn scene_has_camera_and_animated_hero() {
    let (mut world, _) = world_with_scene();

    assert_eq!(world.query::<&Camera>().iter(&world).count(), 1);
    let mut q = world.query::<(&Sprite, &SpriteAnimation)>();
    let (sprite, anim) = q.single(&world).expect("exactly one animated hero");
    assert_eq!(sprite.texture, "hero");
    assert_eq!(sprite.columns, HERO_COLUMNS);
    assert!(anim.playing);
}

#[test]
fn hero_frame_advances_with_time() {
    let (mut world, mut schedule) = world_with_scene();

    for _ in 0..30 {
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        schedule.run(&mut world);
    }

    let mut q = world.query::<&Sprite>();
    let sprite = q.single(&world).unwrap();
    assert_ne!(sprite.index, 0, "animationen står stilla");
    assert!(sprite.index < HERO_COLUMNS);
}

#[test]
fn hero_texture_matches_grid() {
    let (rgba, width, height) = hero_texture_rgba();
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    assert_eq!(width % HERO_COLUMNS, 0, "bredden måste dela sig i rutor");
}
