//! Launchern: skärmarna, inställningarna och vägen in i spelet. Allt körs utan GPU och fönster.

use bevy_ecs::prelude::*;
use ymer_runtime::doc_host::{DocumentView, run_ui_frame};
use ymer_runtime::launcher::{
    Launcher, LauncherConfig, LauncherState, ModEntry, ModSupport, Screen, UiScalePreset,
};
use ymer_runtime::settings::{Settings, WindowMode};
use ymer_ui::prelude::*;

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1280.0,
    height: 720.0,
};

/// Spelets egen vy: bara en markör så att testen ser när den visas.
struct Game;
impl DocumentView for Game {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        Some(Document::new(
            Node::panel().with_child(Node::label("spelet").with_id("game.marker")),
        ))
    }
    fn handle(&mut self, _: &mut World, _: &Events) {}
}

fn mods(ids: &[&str]) -> Option<ModSupport> {
    Some(ModSupport {
        entries: ids
            .iter()
            .map(|id| ModEntry {
                id: id.to_string(),
                name: id.to_string(),
                enabled: false,
                error: None,
            })
            .collect(),
    })
}

fn setup(mods: Option<ModSupport>) -> (World, Launcher) {
    let mut world = World::new();
    world.insert_resource(LauncherState::new(
        LauncherConfig {
            title: "Askr".into(),
            mods,
        },
        Settings::default(),
    ));
    (world, Launcher::new(Box::new(Game)))
}

fn doc(view: &mut Launcher, world: &mut World) -> Document {
    view.document(world).expect("dokument")
}

fn click(view: &mut Launcher, world: &mut World, id: &str) {
    let m = MonospaceMetrics::default();
    let rect = layout(&doc(view, world), VIEWPORT, &m)
        .rect(id)
        .unwrap_or_else(|| panic!("saknar {id}"));
    let down = Pointer {
        position: rect.center(),
        down: true,
        pressed: true,
        ..Default::default()
    };
    let mut st = State::default();
    run_ui_frame(view, &mut st, world, VIEWPORT, down, &m);
    let up = Pointer {
        position: rect.center(),
        released: true,
        ..Default::default()
    };
    run_ui_frame(view, &mut st, world, VIEWPORT, up, &m);
}

fn changed(id: &str, value: NodeValue) -> Events {
    Events {
        changed: vec![id.into()],
        values: vec![(id.into(), value)],
        ..Default::default()
    }
}

fn state(world: &World) -> &LauncherState {
    world.resource::<LauncherState>()
}

#[test]
fn the_main_screen_offers_play_settings_and_quit() {
    let (mut world, mut view) = setup(None);
    let d = doc(&mut view, &mut world);
    assert!(d.find("launcher.play").is_some());
    assert!(d.find("launcher.settings").is_some());
    #[cfg(not(target_arch = "wasm32"))]
    assert!(d.find("launcher.quit").is_some());
}

#[test]
fn the_mods_button_exists_only_when_the_game_has_mods_enabled() {
    let (mut world, mut view) = setup(None);
    assert!(doc(&mut view, &mut world).find("launcher.mods").is_none());
    let (mut world, mut view) = setup(mods(&[]));
    assert!(doc(&mut view, &mut world).find("launcher.mods").is_some());
}

#[test]
fn clicking_settings_opens_it_and_back_returns_and_asks_to_save() {
    let (mut world, mut view) = setup(None);
    click(&mut view, &mut world, "launcher.settings");
    assert_eq!(state(&world).screen, Screen::Settings);
    assert!(doc(&mut view, &mut world).find("set.vsync").is_some());
    click(&mut view, &mut world, "launcher.back");
    assert_eq!(state(&world).screen, Screen::Main);
    assert!(
        state(&world).requests.save,
        "inställningarna sparas när man lämnar skärmen"
    );
}

#[test]
fn changing_a_setting_updates_it_and_asks_the_app_to_apply_it_live() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().screen = Screen::Settings;
    view.handle(&mut world, &changed("set.vsync", NodeValue::Bool(false)));
    assert!(!state(&world).settings.vsync);
    assert!(state(&world).requests.apply);

    view.handle(&mut world, &changed("set.mode", NodeValue::Index(Some(1))));
    assert_eq!(state(&world).settings.window_mode, WindowMode::Fullscreen);

    view.handle(&mut world, &changed("set.res", NodeValue::Index(Some(2))));
    assert_eq!(state(&world).settings.resolution, (1920, 1080));

    view.handle(&mut world, &changed("set.scale", NodeValue::Index(Some(3))));
    assert_eq!(
        state(&world).settings.ui_scale,
        UiScalePreset::ALL[3].value()
    );
}

#[test]
fn a_saved_resolution_outside_the_presets_is_still_listed_and_selected() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().settings.resolution = (1366, 768);
    world.resource_mut::<LauncherState>().screen = Screen::Settings;
    let d = doc(&mut view, &mut world);
    match &d.find("set.res").expect("dropdown").kind {
        Kind::Dropdown {
            options, selected, ..
        } => {
            let at = selected.expect("vald");
            assert_eq!(options[at], "1366 × 768");
        }
        _ => panic!("set.res är ingen dropdown"),
    }
}

#[test]
fn toggling_a_mod_flips_only_that_mod() {
    let (mut world, mut view) = setup(mods(&["a", "b"]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    view.handle(&mut world, &changed("mod:b", NodeValue::Bool(true)));
    assert_eq!(state(&world).enabled_mods(), vec!["b".to_string()]);
    view.handle(&mut world, &changed("mod:b", NodeValue::Bool(false)));
    assert!(state(&world).enabled_mods().is_empty());
}

#[test]
fn an_empty_mod_list_says_so_instead_of_showing_nothing() {
    let (mut world, mut view) = setup(mods(&[]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    assert!(doc(&mut view, &mut world).find("mods.empty").is_some());
}

#[test]
fn play_hands_the_screen_to_the_game_and_asks_to_save() {
    let (mut world, mut view) = setup(None);
    assert!(
        doc(&mut view, &mut world).find("game.marker").is_none(),
        "menyn döljer spelet"
    );
    click(&mut view, &mut world, "launcher.play");
    assert_eq!(state(&world).screen, Screen::Playing);
    assert!(state(&world).requests.play);
    assert!(state(&world).requests.save);
    assert!(doc(&mut view, &mut world).find("game.marker").is_some());
    assert!(doc(&mut view, &mut world).find("launcher.play").is_none());
}

#[test]
fn a_long_mods_list_is_scrollable() {
    let ids: Vec<String> = (0..30).map(|i| format!("mod{i:02}.pak")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (mut world, mut view) = setup(mods(&refs));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    let document = doc(&mut view, &mut world);
    let list = document.find("mods.list").expect("rullbar lista");
    assert!(matches!(list.kind, Kind::Scroll { .. }));
    assert!(list.find("mod:mod29.pak").is_some(), "alla mods ligger i listan");
    assert!(list.find("launcher.back").is_none(), "Tillbaka ligger utanför listan");
    let rect = layout(&document, VIEWPORT, &MonospaceMetrics::default())
        .rect("launcher.back")
        .unwrap();
    assert!(rect.bottom() <= VIEWPORT.height, "Tillbaka syns i fönstret");
}
