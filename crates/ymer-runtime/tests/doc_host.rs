use std::cell::RefCell;
use std::rc::Rc;

use bevy_ecs::prelude::*;
use ymer_core::Input;
use ymer_runtime::doc_host::*;
use ymer_ui::prelude::*;

/// En vy med en knapp som, när den klickas, räknar upp ett klick.
struct Counter {
    clicks: Rc<RefCell<u32>>,
    visible: bool,
}

impl DocumentView for Counter {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        self.visible.then(|| {
            Document::new(
                Node::panel().with_style(Style::stack()).with_child(
                    Node::button("knapp", "Köp").with_style(
                        Style::default()
                            .with_size(Size::Fixed(100.0), Size::Fixed(40.0))
                            .with_background(Color::rgb(0.2, 0.4, 0.8)),
                    ),
                ),
            )
        })
    }
    fn handle(&mut self, _: &mut World, events: &Events) {
        if events.was_clicked("knapp") {
            *self.clicks.borrow_mut() += 1;
        }
    }
}

fn click(input: &mut Input, x: f32, y: f32) {
    input.set_mouse_position(ymer_core::Vec2::new(x, y));
    input.press_mouse("Left");
}

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 800.0,
    height: 600.0,
};

fn frame(v: &mut Counter, st: &mut State, w: &mut World, scale: f32) -> Option<DrawList> {
    let pointer = pointer_from_input(w.resource::<Input>(), scale);
    let out = run_ui_frame(v, st, w, VIEWPORT, pointer, &MonospaceMetrics::default());
    w.resource_mut::<Input>().end_frame();
    out
}

#[test]
fn click_on_a_button_reaches_the_view_and_blocks_the_game() {
    let clicks = Rc::new(RefCell::new(0));
    let mut view = Counter {
        clicks: clicks.clone(),
        visible: true,
    };
    let (mut st, mut w) = (State::default(), World::new());
    w.insert_resource(Input::default());
    // Pekaren över knappen (uppe i hörnet, 100x40).
    click(&mut w.resource_mut::<Input>(), 50.0, 20.0);
    let drawn = frame(&mut view, &mut st, &mut w, 1.0);
    assert!(drawn.is_some_and(|l| !l.commands.is_empty()));
    assert!(w.resource::<DocumentFocus>().pointer_over);
    w.resource_mut::<Input>().release_mouse("Left");
    frame(&mut view, &mut st, &mut w, 1.0);
    assert_eq!(*clicks.borrow(), 1);
}

#[test]
fn click_outside_the_ui_does_not_count_and_leaves_the_game_the_pointer() {
    let clicks = Rc::new(RefCell::new(0));
    let mut view = Counter {
        clicks: clicks.clone(),
        visible: true,
    };
    let (mut st, mut w) = (State::default(), World::new());
    w.insert_resource(Input::default());
    click(&mut w.resource_mut::<Input>(), 700.0, 500.0);
    frame(&mut view, &mut st, &mut w, 1.0);
    w.resource_mut::<Input>().release_mouse("Left");
    frame(&mut view, &mut st, &mut w, 1.0);
    assert_eq!(*clicks.borrow(), 0);
    assert!(!w.resource::<DocumentFocus>().pointer_over);
}

#[test]
fn hidden_view_draws_nothing_and_never_owns_the_pointer() {
    let mut view = Counter {
        clicks: Rc::default(),
        visible: false,
    };
    let (mut st, mut w) = (State::default(), World::new());
    w.insert_resource(Input::default());
    click(&mut w.resource_mut::<Input>(), 50.0, 20.0);
    assert!(frame(&mut view, &mut st, &mut w, 1.0).is_none());
    assert!(!w.resource::<DocumentFocus>().pointer_over);
}

#[test]
fn pointer_is_converted_from_pixels_to_logical_points() {
    let mut input = Input::default();
    input.set_mouse_position(ymer_core::Vec2::new(200.0, 100.0));
    let p = pointer_from_input(&input, 2.0);
    assert_eq!((p.position.x, p.position.y), (100.0, 50.0));
    // Retina: ett klick vid pixel (180, 70) är punkt (90, 35), alltså på knappen.
    let clicks = Rc::new(RefCell::new(0));
    let mut view = Counter {
        clicks: clicks.clone(),
        visible: true,
    };
    let (mut st, mut w) = (State::default(), World::new());
    w.insert_resource(Input::default());
    click(&mut w.resource_mut::<Input>(), 180.0, 70.0);
    frame(&mut view, &mut st, &mut w, 2.0);
    w.resource_mut::<Input>().release_mouse("Left");
    frame(&mut view, &mut st, &mut w, 2.0);
    assert_eq!(*clicks.borrow(), 1);
}

/// Appens ordning per frame: UI-steget (med klick) körs FÖRE schemat och `end_frame`, annars har
/// nedtryckt/släppt-kanterna redan rensats. `DocHost::update_with` är det steget.
#[test]
fn host_update_sees_click_edges_and_end_frame_comes_after() {
    let clicks = Rc::new(RefCell::new(0));
    let mut host = DocHost::new(
        vec![],
        Box::new(Counter {
            clicks: clicks.clone(),
            visible: true,
        }),
    );
    let mut w = World::new();
    w.insert_resource(Input::default());
    host.prepare_world(&mut w);
    assert!(
        !w.resource::<DocumentFocus>().pointer_over,
        "finns från start"
    );
    let m = MonospaceMetrics::default();
    // Tryck och släpp i samma frame (snabbt klick på webben).
    click(&mut w.resource_mut::<Input>(), 50.0, 20.0);
    w.resource_mut::<Input>().release_mouse("Left");
    host.update_with(&mut w, (800, 600), 1.0, &m);
    w.resource_mut::<Input>().end_frame(); // schemat + end_frame, efter UI-steget
    assert_eq!(*clicks.borrow(), 1);
    assert!(w.resource::<DocumentFocus>().pointer_over);
}

/// Ett textfält: tecken och redigeringstangenter ur `Input` når fältet, vyn får den nya texten,
/// och spelet får veta att tangentbordet är taget.
struct Namer {
    text: String,
    seen: Rc<RefCell<String>>,
    submitted: Rc<RefCell<u32>>,
}

impl DocumentView for Namer {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        Some(Document::new(
            Node::panel().with_style(Style::stack()).with_child(
                Node::text_input("namn", self.text.clone())
                    .with_style(Style::default().with_size(Size::Fixed(200.0), Size::Fixed(30.0))),
            ),
        ))
    }
    fn handle(&mut self, _: &mut World, events: &Events) {
        for (id, text) in &events.texts {
            if id == "namn" {
                self.text = text.clone();
                *self.seen.borrow_mut() = text.clone();
            }
        }
        if events.was_submitted("namn") {
            *self.submitted.borrow_mut() += 1;
        }
    }
}

#[test]
fn typed_text_and_edit_keys_reach_a_text_field_and_capture_the_keyboard() {
    let seen = Rc::new(RefCell::new(String::new()));
    let submitted = Rc::new(RefCell::new(0));
    let mut host = DocHost::new(
        vec![],
        Box::new(Namer {
            text: String::new(),
            seen: seen.clone(),
            submitted: submitted.clone(),
        }),
    );
    let mut w = World::new();
    w.insert_resource(Input::default());
    host.prepare_world(&mut w);
    let m = MonospaceMetrics::default();
    let step = |host: &mut DocHost, w: &mut World| {
        host.update_with(w, (800, 600), 1.0, &m);
        w.resource_mut::<Input>().end_frame();
    };

    // Klicka i fältet för att ge det fokus.
    click(&mut w.resource_mut::<Input>(), 20.0, 15.0);
    w.resource_mut::<Input>().release_mouse("Left");
    step(&mut host, &mut w);
    assert!(w.resource::<DocumentFocus>().keyboard_captured);

    w.resource_mut::<Input>().push_text("Åke");
    step(&mut host, &mut w);
    assert_eq!(*seen.borrow(), "Åke");

    w.resource_mut::<Input>().press("Backspace");
    step(&mut host, &mut w);
    assert_eq!(*seen.borrow(), "Åk");

    w.resource_mut::<Input>().press("Enter");
    step(&mut host, &mut w);
    assert_eq!(*submitted.borrow(), 1);
}

#[test]
fn key_events_feed_input_with_text_and_repeat() {
    let mut input = Input::default();
    apply_key_event(&mut input, "KeyA", true, false, Some("a"));
    assert!(input.just_pressed("KeyA"));
    assert_eq!(input.typed_text(), "a");
    input.end_frame();

    // Upprepning ger nytt tryck (för Backspace/pilar) och ny text.
    apply_key_event(&mut input, "KeyA", true, true, Some("a"));
    assert!(input.just_pressed("KeyA"));
    assert_eq!(input.typed_text(), "a");
    input.end_frame();

    // Styrtecken (Enter, Backspace, Escape) är inte text.
    apply_key_event(&mut input, "Enter", true, false, Some("\r"));
    apply_key_event(&mut input, "Backspace", true, false, Some("\u{8}"));
    assert_eq!(input.typed_text(), "");
    // Släpp skriver ingenting.
    apply_key_event(&mut input, "KeyA", false, false, Some("a"));
    assert_eq!(input.typed_text(), "");
    assert!(input.just_released("KeyA"));
}

/// Remembers the size `DocumentView::viewport` last reported, as a game's view does.
struct ViewportProbe(Rc<RefCell<Option<Rect>>>);

impl DocumentView for ViewportProbe {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        None
    }
    fn handle(&mut self, _: &mut World, _: &Events) {}
    fn viewport(&mut self, viewport: Rect) {
        *self.0.borrow_mut() = Some(viewport);
    }
}

fn world_with_input() -> World {
    let mut w = World::new();
    w.insert_resource(Input::default());
    w
}

const LOGICAL: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 800.0,
    height: 450.0,
};

#[test]
fn the_game_view_gets_the_logical_viewport() {
    let seen = Rc::new(RefCell::new(None));
    let mut host = DocHost::new(vec![], Box::new(ViewportProbe(seen.clone())));
    let mut w = world_with_input();
    host.update_with(&mut w, (1600, 900), 2.0, &MonospaceMetrics::default());
    assert_eq!(*seen.borrow(), Some(LOGICAL));
}

#[test]
fn the_console_layer_forwards_the_viewport_to_the_game_view() {
    let seen = Rc::new(RefCell::new(None));
    let mut host = DocHost::new(vec![], Box::new(ViewportProbe(seen.clone())))
        .with_console(ymer_runtime::console::ConsoleLayer::new());
    let mut w = world_with_input();
    host.update_with(&mut w, (1600, 900), 2.0, &MonospaceMetrics::default());
    assert_eq!(*seen.borrow(), Some(LOGICAL));
}

/// A wrapper installed with `wrap_view` has to forward `viewport` itself (the trait default
/// does nothing); this one does, and the inner view still sees the size.
#[test]
fn a_view_wrapped_with_wrap_view_that_forwards_still_sees_the_viewport() {
    struct Forward(Box<dyn DocumentView>);
    impl DocumentView for Forward {
        fn document(&mut self, w: &mut World) -> Option<Document> {
            self.0.document(w)
        }
        fn handle(&mut self, w: &mut World, e: &Events) {
            self.0.handle(w, e);
        }
        fn viewport(&mut self, v: Rect) {
            self.0.viewport(v);
        }
    }
    let seen = Rc::new(RefCell::new(None));
    let mut host = DocHost::new(vec![], Box::new(ViewportProbe(seen.clone())))
        .with_console(ymer_runtime::console::ConsoleLayer::new());
    host.wrap_view(|inner| Box::new(Forward(inner)));
    let mut w = world_with_input();
    host.update_with(&mut w, (1600, 900), 2.0, &MonospaceMetrics::default());
    assert_eq!(*seen.borrow(), Some(LOGICAL));
}
