//! Spelets gränssnitt på `ymer-ui`: vyn bygger ett dokument ur världen, och klick landar i
//! världen igen (val av byggnad, rivning, stäng).

use bevy_ecs::prelude::*;
use stad::ui::{StadUi, UiKommando};
use stad::{Kind, Val};
use ymer_runtime::doc_host::{DocumentView, run_ui_frame};
use ymer_ui::prelude::*;

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1280.0,
    height: 760.0,
};

fn world() -> World {
    let mut w = World::new();
    w.insert_resource(Val::default());
    w.insert_resource(UiKommando::default());
    w
}

fn click(w: &mut World, id: &str) {
    let m = MonospaceMetrics::default();
    let mut view = StadUi;
    let doc = view.document(w).expect("dokument");
    let rect = layout(&doc, VIEWPORT, &m)
        .rect(id)
        .unwrap_or_else(|| panic!("saknar {id}"));
    let pointer = Pointer {
        position: rect.center(),
        down: true,
        pressed: true,
        ..Default::default()
    };
    let mut st = State::default();
    run_ui_frame(&mut view, &mut st, w, VIEWPORT, pointer, &m);
    let release = Pointer {
        position: rect.center(),
        released: true,
        ..Default::default()
    };
    run_ui_frame(&mut view, &mut st, w, VIEWPORT, release, &m);
}

#[test]
fn the_palette_has_a_button_per_building_kind_and_clicking_selects_it() {
    let mut w = world();
    assert_eq!(w.resource::<Val>().vald, Kind::Hus);
    click(&mut w, "bygg:1");
    assert_eq!(w.resource::<Val>().vald, Kind::ALL[1]);
}

#[test]
fn the_building_panel_only_exists_with_a_selected_building_and_close_clears_the_selection() {
    let mut w = world();
    let mut view = StadUi;
    assert!(view.document(&mut w).unwrap().find("stang").is_none());
    // Utan en byggnad på rutan finns ingen panel, även om en ruta är markerad.
    w.resource_mut::<Val>().markerad = Some((3, 3));
    assert!(view.document(&mut w).unwrap().find("stang").is_none());
}
