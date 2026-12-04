//! Launchern: skärmarna, inställningarna och vägen in i spelet. Allt körs utan GPU och fönster.

use bevy_ecs::prelude::*;
use ymer_mod::ModPack;
use ymer_runtime::doc_host::{DocumentView, run_ui_frame};
use ymer_runtime::launcher::{
    Launcher, LauncherConfig, LauncherState, ModEntry, ModSupport, Screen, UiScalePreset,
};
use ymer_runtime::mod_store::WebModEvent;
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
        ..Default::default()
    })
}

fn setup(mods: Option<ModSupport>) -> (World, Launcher) {
    let mut world = World::new();
    world.insert_resource(LauncherState::new(
        LauncherConfig {
            title: "Askr".into(),
            mods,
            ..Default::default()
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
    assert!(
        list.find("mod:mod29.pak").is_some(),
        "alla mods ligger i listan"
    );
    assert!(
        list.find("launcher.back").is_none(),
        "Tillbaka ligger utanför listan"
    );
    let rect = layout(&document, VIEWPORT, &MonospaceMetrics::default())
        .rect("launcher.back")
        .unwrap();
    assert!(rect.bottom() <= VIEWPORT.height, "Tillbaka syns i fönstret");
}

fn addable(ids: &[&str]) -> Option<ModSupport> {
    mods(ids).map(|m| ModSupport { can_add: true, ..m })
}

#[test]
fn add_button_exists_only_when_the_game_can_add_mods() {
    let (mut world, mut view) = setup(mods(&["a.pak"]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    let d = doc(&mut view, &mut world);
    assert!(d.find("mods.add").is_none() && d.find("mods.remove:a.pak").is_none());

    let (mut world, mut view) = setup(addable(&["a.pak"]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    let d = doc(&mut view, &mut world);
    assert!(d.find("mods.add").is_some() && d.find("mods.remove:a.pak").is_some());
}

#[test]
fn clicking_add_sets_the_request() {
    let (mut world, mut view) = setup(addable(&[]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    click(&mut view, &mut world, "mods.add");
    assert!(world.resource::<LauncherState>().requests.add_mod);
}

#[test]
fn clicking_remove_sets_remove_mod_and_the_request_is_taken_by_the_app() {
    let (mut world, mut view) = setup(addable(&["a.pak", "b.pak"]));
    world.resource_mut::<LauncherState>().screen = Screen::Mods;
    click(&mut view, &mut world, "mods.remove:b.pak");
    let taken = std::mem::take(&mut world.resource_mut::<LauncherState>().requests);
    assert_eq!(taken.remove_mod.as_deref(), Some("b.pak"));
    assert!(
        world
            .resource::<LauncherState>()
            .requests
            .remove_mod
            .is_none()
    );
}

#[test]
fn removing_an_enabled_mod_also_drops_it_from_settings_enabled_mods() {
    let settings = Settings {
        enabled_mods: vec!["a.pak".into(), "b.pak".into()],
        ..Default::default()
    };
    let mut state = LauncherState::new(
        LauncherConfig {
            title: "x".into(),
            mods: addable(&["a.pak", "b.pak"]),
            ..Default::default()
        },
        settings,
    );
    assert_eq!(state.enabled_mods(), ["a.pak", "b.pak"]);
    state.remove_mod("a.pak");
    assert_eq!(state.enabled_mods(), ["b.pak"]);
    assert_eq!(state.settings.enabled_mods, ["b.pak"]);
    assert!(state.requests.save);
}

#[test]
fn stale_ids_in_saved_enabled_mods_are_ignored() {
    let settings = Settings {
        enabled_mods: vec!["gone.pak".into(), "a.pak".into()],
        ..Default::default()
    };
    let state = LauncherState::new(
        LauncherConfig {
            title: "x".into(),
            mods: mods(&["a.pak"]),
            ..Default::default()
        },
        settings,
    );
    assert_eq!(state.enabled_mods(), ["a.pak"]);
}

fn pak_bytes(id: &str, name: &str) -> Vec<u8> {
    let manifest = format!(r#"{{"id":"{id}","version":"1.0.0","api":1,"name":"{name}"}}"#);
    ModPack::from_files(vec![("mod.json".into(), manifest.into_bytes())])
        .unwrap()
        .to_pak_bytes()
        .unwrap()
}

fn web_state(enabled: &[&str]) -> LauncherState {
    LauncherState::new(
        LauncherConfig {
            title: "x".into(),
            mods: Some(ModSupport {
                can_add: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        Settings {
            enabled_mods: enabled.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        },
    )
}

fn ids(state: &LauncherState) -> Vec<String> {
    state
        .config
        .mods
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|e| e.id.clone())
        .collect()
}

#[test]
fn restored_mods_fill_the_list_and_apply_saved_choices() {
    let mut state = web_state(&["b.pak", "gone.pak"]);
    let to_store = state.apply_web_event(WebModEvent::Restored(vec![
        ("b.pak".into(), pak_bytes("b", "Bee")),
        ("a.pak".into(), pak_bytes("a", "Ay")),
    ]));
    assert_eq!(ids(&state), ["a.pak", "b.pak"]);
    assert_eq!(state.enabled_mods(), ["b.pak"]);
    assert!(
        to_store.is_empty(),
        "det som återställs ligger redan i lagret"
    );
}

#[test]
fn a_picked_mod_is_listed_stored_and_starts_disabled() {
    let mut state = web_state(&[]);
    let bytes = pak_bytes("a", "Ay");
    let to_store =
        state.apply_web_event(WebModEvent::Picked(vec![("a.pak".into(), bytes.clone())]));
    assert_eq!(ids(&state), ["a.pak"]);
    assert!(state.enabled_mods().is_empty());
    assert_eq!(to_store, vec![("a.pak".to_string(), bytes)]);
    assert!(state.notice.is_none());
}

#[test]
fn a_picked_duplicate_name_replaces_the_entry_and_sets_a_notice() {
    let mut state = web_state(&["a.pak"]);
    state.apply_web_event(WebModEvent::Restored(vec![(
        "a.pak".into(),
        pak_bytes("a", "Gammal"),
    )]));
    let to_store = state.apply_web_event(WebModEvent::Picked(vec![(
        "a.pak".into(),
        pak_bytes("a", "Ny"),
    )]));
    let entries = &state.config.mods.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert!(entries[0].name.contains("Ny"));
    assert!(entries[0].enabled, "valet för samma filnamn behålls");
    assert_eq!(
        state.notice.as_deref(),
        Some("a.pak ersatte en tidigare fil med samma namn.")
    );
    assert_eq!(to_store.len(), 1);
}

#[test]
fn store_failure_sets_the_not_remembered_notice_but_keeps_the_mod() {
    let mut state = web_state(&[]);
    state.apply_web_event(WebModEvent::Picked(vec![(
        "a.pak".into(),
        pak_bytes("a", "Ay"),
    )]));
    state.apply_web_event(WebModEvent::StoreFailed("QuotaExceeded".into()));
    assert_eq!(ids(&state), ["a.pak"]);
    let notice = state.notice.clone().unwrap();
    assert!(
        notice.contains("minns inte") && notice.contains("QuotaExceeded"),
        "{notice}"
    );
}

#[test]
fn a_bad_pak_is_listed_with_its_error() {
    let mut state = web_state(&[]);
    let to_store = state.apply_web_event(WebModEvent::Picked(vec![(
        "trasig.pak".into(),
        b"x".to_vec(),
    )]));
    let entry = &state.config.mods.as_ref().unwrap().entries[0];
    assert!(entry.error.is_some() && !entry.enabled);
    assert!(
        state
            .notice
            .as_deref()
            .unwrap()
            .starts_with("trasig.pak kan inte läsas: ")
    );
    assert!(
        to_store.is_empty(),
        "ett paket som inte går att läsa sparas inte"
    );
}

#[test]
fn two_enabled_paks_with_the_same_manifest_id_cannot_both_be_on() {
    let mut state = web_state(&["a.pak", "b.pak"]);
    state.apply_web_event(WebModEvent::Restored(vec![
        ("a.pak".into(), pak_bytes("samma", "A")),
        ("b.pak".into(), pak_bytes("samma", "B")),
    ]));
    assert_eq!(state.enabled_mods(), ["a.pak"]);
    assert!(state.notice.as_deref().unwrap().contains("samma"));
    assert_eq!(state.settings.enabled_mods, ["a.pak"]);
}

#[test]
fn the_vanilla_manifest_id_cannot_be_switched_on() {
    let mut state = web_state(&["a.pak"]);
    state.apply_web_event(WebModEvent::Restored(vec![(
        "a.pak".into(),
        pak_bytes("askr", "Fake"),
    )]));
    assert!(state.enabled_mods().is_empty());
}

#[test]
fn the_storage_warning_survives_clicks_that_clear_the_notice() {
    let mut state = web_state(&[]);
    state.apply_web_event(WebModEvent::Unavailable("x".into()));
    state.notice = None; // t.ex. ett klick på Lägg till
    state.screen = Screen::Mods;
    let mut world = World::new();
    world.insert_resource(state);
    let mut view = Launcher::new(Box::new(Game));
    assert!(
        doc(&mut view, &mut world)
            .find("mods.storage_warning")
            .is_some()
    );
}

#[test]
fn a_rejected_file_sets_a_notice_and_is_not_listed() {
    let mut state = web_state(&[]);
    state.apply_web_event(WebModEvent::Rejected("film.pak är för stor".into()));
    assert_eq!(state.notice.as_deref(), Some("film.pak är för stor"));
    assert!(ids(&state).is_empty());
}

// ---------------------------------------------------------------- Esc och pausmeny

fn press_escape(world: &mut World) {
    let mut input = world.get_resource_or_insert_with(ymer_core::Input::default);
    input.end_frame();
    input.press("Escape");
}

fn esc(view: &mut Launcher, world: &mut World, captured: bool) {
    press_escape(world);
    view.handle(
        world,
        &Events {
            keyboard_captured: captured,
            ..Default::default()
        },
    );
    // Som appen: framen slutar och tangenten släpps, så Esc inte räknas igen nästa frame.
    let mut input = world.resource_mut::<ymer_core::Input>();
    input.end_frame();
    input.release("Escape");
}

#[test]
fn esc_in_the_game_opens_the_pause_menu_and_resume_does_not_rerun_setup() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().screen = Screen::Playing;
    esc(&mut view, &mut world, false);
    let state = world.resource::<LauncherState>();
    assert_eq!(state.screen, Screen::Main);
    assert!(state.paused);

    click(&mut view, &mut world, "launcher.play");
    let state = world.resource::<LauncherState>();
    assert_eq!(state.screen, Screen::Playing);
    assert!(!state.requests.play, "spelet är redan startat");
}

#[test]
fn esc_on_the_paused_main_menu_resumes() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().screen = Screen::Playing;
    esc(&mut view, &mut world, false);
    esc(&mut view, &mut world, false);
    assert_eq!(world.resource::<LauncherState>().screen, Screen::Playing);
}

#[test]
fn esc_in_a_submenu_goes_back_to_the_main_menu() {
    let (mut world, mut view) = setup(mods(&[]));
    world.resource_mut::<LauncherState>().screen = Screen::Settings;
    esc(&mut view, &mut world, false);
    let state = world.resource::<LauncherState>();
    assert_eq!(state.screen, Screen::Main);
    assert!(state.requests.save, "som Tillbaka");
    assert!(!state.requests.quit);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn esc_on_the_unpaused_main_menu_quits_on_native() {
    let (mut world, mut view) = setup(None);
    esc(&mut view, &mut world, false);
    assert!(world.resource::<LauncherState>().requests.quit);
}

#[test]
fn esc_while_typing_is_left_to_the_text_field() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().screen = Screen::Playing;
    esc(&mut view, &mut world, true);
    assert_eq!(world.resource::<LauncherState>().screen, Screen::Playing);
}

#[test]
fn the_paused_main_menu_says_continue_instead_of_play() {
    let (mut world, mut view) = setup(None);
    world.resource_mut::<LauncherState>().screen = Screen::Playing;
    esc(&mut view, &mut world, false);
    let d = doc(&mut view, &mut world);
    let Kind::Button { text: label, .. } = &d.find("launcher.play").unwrap().kind else {
        panic!("knapp")
    };
    assert_eq!(label, "Fortsätt");
}

fn game_screen_setup() -> (World, Launcher) {
    let mut world = World::new();
    world.insert_resource(LauncherState::new(
        LauncherConfig {
            title: "Askr".into(),
            game_screen: true,
            ..Default::default()
        },
        Settings::default(),
    ));
    (world, Launcher::new(Box::new(Game)))
}

#[test]
fn play_opens_the_game_screen_when_the_game_has_one() {
    let (mut world, mut view) = game_screen_setup();
    click(&mut view, &mut world, "launcher.play");
    let st = state(&world);
    assert_eq!(st.screen, Screen::Game);
    assert!(
        !st.requests.play,
        "spelet startar inte förrän det själv säger till"
    );
    assert!(doc(&mut view, &mut world).find("game.marker").is_some());
}

#[test]
fn begin_play_starts_the_game_from_the_game_screen() {
    let (mut world, mut view) = game_screen_setup();
    click(&mut view, &mut world, "launcher.play");
    world.resource_mut::<LauncherState>().begin_play();
    let st = state(&world);
    assert_eq!(st.screen, Screen::Playing);
    assert!(st.requests.play);
    assert!(st.requests.save);
}

#[test]
fn escape_on_the_game_screen_goes_back_to_main_without_pausing() {
    let (mut world, _view) = game_screen_setup();
    world.resource_mut::<LauncherState>().screen = Screen::Game;
    world.resource_mut::<LauncherState>().on_escape();
    let st = state(&world);
    assert_eq!(st.screen, Screen::Main);
    assert!(!st.paused);
}

#[test]
fn without_a_game_screen_play_still_starts_directly() {
    let (mut world, mut view) = setup(None);
    click(&mut view, &mut world, "launcher.play");
    let st = state(&world);
    assert_eq!(st.screen, Screen::Playing);
    assert!(st.requests.play);
}

#[test]
fn resuming_from_pause_skips_the_game_screen() {
    let (mut world, mut view) = game_screen_setup();
    {
        let mut st = world.resource_mut::<LauncherState>();
        st.screen = Screen::Main;
        st.paused = true;
    }
    click(&mut view, &mut world, "launcher.play");
    let st = state(&world);
    assert_eq!(st.screen, Screen::Playing);
    assert!(!st.requests.play);
}

#[test]
fn the_menu_building_blocks_are_public_for_game_screens() {
    use ymer_runtime::launcher::{ACCENT, button, field, screen};
    let doc = screen(
        "Egen skärm",
        Some("under"),
        vec![
            field("Namn", Node::text_input("namn", "")),
            button("go", "Kör", ACCENT),
        ],
    );
    assert!(doc.find("go").is_some());
    assert!(doc.find("namn").is_some());
}
