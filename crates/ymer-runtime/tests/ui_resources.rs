//! UiDocument och UiEvents bor i ymer-runtime, inte i ymer-core.

use ymer_runtime::prelude::*;
use ymer_runtime::{UiDocument, UiEvents};

#[test]
fn ui_resources_live_in_runtime_and_work_as_ecs_resources() {
    let mut world = World::new();
    world.insert_resource(UiDocument::default());
    world.insert_resource(UiEvents::default());

    let _doc: &ymer_ui::Document = &world.resource::<UiDocument>();
    let _events: &ymer_ui::Events = &world.resource::<UiEvents>();
    let _ = &mut world.resource_mut::<UiDocument>().0;
}
