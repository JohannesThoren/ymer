use ymer_runtime::prelude::*;
use ymer_runtime::init_logging;
use web_sprite::{hero_texture_rgba, spawn_scene};

fn main() -> anyhow::Result<()> {
    init_logging();

    App::new(AppConfig {
        title: "web-sprite".into(),
        width: 960,
        height: 540,
    })
    .with_setup(|world, renderer, assets| {
        let (rgba, width, height) = hero_texture_rgba();
        let id = renderer.add_texture(&rgba, width, height, "hero");
        assets.register_texture("hero", id);
        spawn_scene(world);
    })
    .add_systems((ymer_core::animate_sprites, propagate_transforms).chain())
    .run()
}
