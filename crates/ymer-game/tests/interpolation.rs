//! Fast steg, fri ritning: sprites och kameran ritas mellan läget före och efter senaste steget.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use ymer_core::{Camera, GlobalTransform, Sprite, TextureId, Transform, propagate_transforms};
use ymer_game::render::{Interpolation, build_render_list_interpolated, build_render_list_sized};
use ymer_gfx::Assets;

fn assets() -> Assets {
    let mut a = Assets::default();
    a.register_texture("a.png", TextureId(1));
    a
}

fn world() -> (World, Entity, Entity) {
    let mut world = World::new();
    let camera = world
        .spawn((
            Transform::from_xyz(0.0, 0.0, 10.0),
            GlobalTransform::default(),
            Camera {
                orthographic: true,
                ortho_height: 12.0,
                ..Default::default()
            },
        ))
        .id();
    let sprite = world
        .spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::default(),
            Sprite::new("a.png", 1.0, 1.0),
        ))
        .id();
    world.run_system_once(propagate_transforms).unwrap();
    (world, camera, sprite)
}

fn move_to(world: &mut World, entity: Entity, x: f32) {
    world.get_mut::<Transform>(entity).unwrap().translation.x = x;
    world.run_system_once(propagate_transforms).unwrap();
}

fn sprite_x(world: &mut World, i: &Interpolation) -> f32 {
    let list = build_render_list_interpolated(world, 400, 240, &assets(), i);
    list.sprite_items[0].transform.w_axis.x
}

#[test]
fn a_sprite_is_drawn_between_the_last_two_steps() {
    let (mut world, _, sprite) = world();
    let mut i = Interpolation::default();
    i.snapshot(&mut world);
    move_to(&mut world, sprite, 1.0);
    for (alpha, want) in [(0.0, 0.0), (0.25, 0.25), (0.5, 0.5), (1.0, 1.0), (2.0, 1.0)] {
        i.alpha = alpha;
        assert!(
            (sprite_x(&mut world, &i) - want).abs() < 1e-5,
            "alpha {alpha}"
        );
    }
}

#[test]
fn alpha_one_is_the_plain_list() {
    let (mut world, camera, sprite) = world();
    let mut i = Interpolation::default();
    i.snapshot(&mut world);
    move_to(&mut world, sprite, 0.7);
    move_to(&mut world, camera, 0.4);
    i.alpha = 1.0;
    let plain = build_render_list_sized(&mut world, 400, 240, &assets());
    let blended = build_render_list_interpolated(&mut world, 400, 240, &assets(), &i);
    assert_eq!(plain.sprite_items, blended.sprite_items);
    assert_eq!(plain.view_proj, blended.view_proj);
}

#[test]
fn the_camera_is_blended_too() {
    let (mut world, camera, _) = world();
    let mut i = Interpolation::default();
    i.snapshot(&mut world);
    move_to(&mut world, camera, 2.0);
    i.alpha = 0.5;
    let half = build_render_list_interpolated(&mut world, 400, 240, &assets(), &i);
    // Kameran står på x = 1: samma bild som om den stod där på riktigt.
    move_to(&mut world, camera, 1.0);
    let there = build_render_list_sized(&mut world, 400, 240, &assets());
    assert_eq!(half.view_proj, there.view_proj);
}

#[test]
fn a_jump_is_not_blended() {
    let (mut world, _, sprite) = world();
    let mut i = Interpolation::default();
    i.snapshot(&mut world);
    // Ett nytt rum: längre än ett steg någonsin går.
    move_to(&mut world, sprite, 40.0);
    i.alpha = 0.5;
    assert!((sprite_x(&mut world, &i) - 40.0).abs() < 1e-5);
}

#[test]
fn a_new_entity_has_nothing_to_blend_from() {
    let (mut world, _, _) = world();
    let mut i = Interpolation::default();
    i.snapshot(&mut world);
    world.spawn((
        Transform::from_xyz(5.0, 0.0, 0.0),
        GlobalTransform::default(),
        Sprite::new("a.png", 1.0, 1.0),
    ));
    world.run_system_once(propagate_transforms).unwrap();
    i.alpha = 0.0;
    let list = build_render_list_interpolated(&mut world, 400, 240, &assets(), &i);
    assert!(
        list.sprite_items
            .iter()
            .any(|s| (s.transform.w_axis.x - 5.0).abs() < 1e-5)
    );
}
