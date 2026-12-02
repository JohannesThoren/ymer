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
