//! Textredigering: markering, Ctrl+A, klick som sätter markören där man
//! klickade, och att texten och markören hamnar på rätt ställe i fältet.
//!
//! Mätningen är monospace med teckenstorlek 20, så ett tecken är 10 px brett
//! och en rad 20 px hög. Fälten har 10 px utfyllnad åt sidorna.

use ymer_ui::prelude::*;
use ymer_ui::{Command, Input, Key, LaidOut};

const SIZE: f32 = 20.0;
const ADVANCE: f32 = 10.0;
const LINE: f32 = 20.0;

fn metrics() -> MonospaceMetrics {
    MonospaceMetrics {
        advance: 0.5,
        line_height: 1.0,
    }
}

fn viewport() -> Rect {
    Rect::new(0.0, 0.0, 600.0, 400.0)
}

struct Harness {
    document: Document,
    state: State,
}

impl Harness {
    fn new(field: Node) -> Self {
        Self {
            document: Document::new(
                Node::panel()
                    .with_style(
                        Style::column()
                            .with_size(Size::Fill, Size::Fill)
                            .with_gap(4.0),
                    )
                    .with_children([field, Node::button("annat", "Annat")]),
            ),
            state: State::default(),
        }
    }

    fn input(text: &str) -> Self {
        Self::new(Node::text_input("f", text).with_style(field_style(40.0)))
    }

    fn area(text: &str) -> Self {
        Self::new(Node::text_area("f", text, 3).with_style(field_style(70.0)))
    }

    fn laid_out(&self) -> LaidOut {
        layout(&self.document, viewport(), &metrics())
    }

    fn inner(&self) -> Rect {
        self.laid_out().placed("f").unwrap().inner
    }

    fn feed(&mut self, input: Input) -> Events {
        let laid_out = self.laid_out();
        self.state
            .update_measured(&mut self.document, &laid_out, &input, &metrics())
    }

    fn pointer(&mut self, pointer: Pointer) -> Events {
        self.feed(Input::from_pointer(pointer))
    }

    fn press_at(&mut self, at: Vec2, double: bool) {
        self.pointer(Pointer {
            position: at,
            down: true,
            pressed: true,
            double,
            ..Default::default()
        });
    }

    fn release_at(&mut self, at: Vec2) {
        self.pointer(Pointer {
            position: at,
            released: true,
            ..Default::default()
        });
    }

    fn click(&mut self, at: Vec2) {
        self.press_at(at, false);
        self.release_at(at);
    }

    fn focus(&mut self) {
        let inner = self.inner();
        // Till höger om all text: markören hamnar sist.
        self.click(Vec2::new(inner.right() - 1.0, inner.y + 2.0));
    }

    fn type_text(&mut self, text: &str) -> Events {
        self.feed(Input {
            text: text.into(),
            ..Default::default()
        })
    }

    fn key(&mut self, key: Key) -> Events {
        self.feed(Input {
            keys: vec![key],
            ..Default::default()
        })
    }

    fn shift(&mut self, key: Key) -> Events {
        self.feed(Input {
            keys: vec![key],
            shift: true,
            ..Default::default()
        })
    }

    fn text(&self) -> String {
        self.document
            .find("f")
            .unwrap()
            .kind
            .text()
            .unwrap()
            .to_string()
    }

    fn draw(&self) -> Vec<(Rect, Command)> {
        draw_with(&self.document, &self.laid_out(), &self.state, &metrics())
            .commands
            .into_iter()
            .map(|c| (c.clip, c.command))
            .collect()
    }

    /// Fältets egna textkommandon och rektanglar inom fältet (bakgrunden undantagen).
    fn field_text(&self) -> (Rect, Rect) {
        let rect = self.laid_out().rect("f").unwrap();
        self.draw()
            .into_iter()
            .find_map(|(clip, c)| match c {
                // Rullad text kan börja långt till vänster om fältet; höjden avgör.
                Command::Text { rect: r, text, .. }
                    if text != "Annat" && r.center().y > rect.y && r.center().y < rect.bottom() =>
                {
                    Some((r, clip))
                }
                _ => None,
            })
            .expect("fältet ritar sin text")
    }

    fn caret(&self) -> Rect {
        let field = self.laid_out().rect("f").unwrap();
        self.draw()
            .into_iter()
            .find_map(|(_, c)| match c {
                Command::Rect { rect, .. }
                    if rect.width <= 2.0 && field.contains(rect.center()) =>
                {
                    Some(rect)
                }
                _ => None,
            })
            .expect("markören ritas")
    }

    /// Markeringsrutor: rektanglar inne i fältet som varken är bakgrund eller markör.
    fn highlights(&self) -> Vec<Rect> {
        let field = self.laid_out().rect("f").unwrap();
        self.draw()
            .into_iter()
            .filter_map(|(_, c)| match c {
                Command::Rect { rect, .. }
                    if rect.width > 2.0 && rect != field && field.contains(rect.center()) =>
                {
                    Some(rect)
                }
                _ => None,
            })
            .collect()
    }
}

fn field_style(height: f32) -> Style {
    Style::default()
        .with_size(Size::Fixed(300.0), Size::Fixed(height))
        .with_padding(Edges::symmetric(10.0, 6.0))
        .with_background(Color::rgb(0.1, 0.1, 0.1))
        .with_font_size(SIZE)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

// ------------------------------------------------------- klick och markör

#[test]
fn a_click_puts_the_caret_at_the_nearest_character_not_at_the_end() {
    let mut h = Harness::input("abcdef");
    let inner = h.inner();
    // 2,4 tecken in: närmast gränsen efter "ab".
    h.click(Vec2::new(inner.x + 2.4 * ADVANCE, inner.center().y));
    assert_eq!(h.state.caret, 2);
    h.type_text("X");
    assert_eq!(h.text(), "abXcdef");

    // 2,6 tecken in avrundas uppåt.
    h.click(Vec2::new(inner.x + 2.6 * ADVANCE, inner.center().y));
    assert_eq!(h.state.caret, 3);
}

#[test]
fn a_click_in_the_padding_goes_to_the_start_or_the_end() {
    let mut h = Harness::input("abc");
    let rect = h.laid_out().rect("f").unwrap();
    h.click(Vec2::new(rect.x + 2.0, rect.center().y));
    assert_eq!(h.state.caret, 0);
    h.click(Vec2::new(rect.right() - 2.0, rect.center().y));
    assert_eq!(h.state.caret, 3);
}

#[test]
fn a_click_measures_with_the_font_it_is_given() {
    /// "i" är smalt, allt annat brett.
    struct Narrow;
    impl TextMeasure for Narrow {
        fn measure(&self, text: &str, size: f32) -> Vec2 {
            let w: f32 = text
                .chars()
                .map(|c| if c == 'i' { 2.0 } else { 10.0 })
                .sum();
            Vec2::new(w, size)
        }
    }
    let mut document = Document::new(
        Node::panel()
            .with_style(Style::column().with_size(Size::Fill, Size::Fill))
            .with_child(Node::text_input("f", "iiiiW").with_style(field_style(40.0))),
    );
    let laid_out = layout(&document, viewport(), &Narrow);
    let inner = laid_out.placed("f").unwrap().inner;
    let mut state = State::default();
    // Fyra smala i:n är 8 px; 9 px in ligger närmast efter dem.
    let at = Vec2::new(inner.x + 9.0, inner.center().y);
    for pointer in [
        Pointer {
            position: at,
            down: true,
            pressed: true,
            ..Default::default()
        },
        Pointer {
            position: at,
            released: true,
            ..Default::default()
        },
    ] {
        state.update_measured(
            &mut document,
            &laid_out,
            &Input::from_pointer(pointer),
            &Narrow,
        );
    }
    assert_eq!(state.caret, 4);
}

// ------------------------------------------------------------- markering

#[test]
fn select_all_then_typing_replaces_everything() {
    let mut h = Harness::input("hej hopp");
    h.focus();
    h.key(Key::SelectAll);
    assert_eq!(h.state.selection(), Some((0, 8)));
    let events = h.type_text("x");
    assert_eq!(h.text(), "x");
    assert!(events.was_changed("f"));
    assert_eq!(h.state.selection(), None);
}

#[test]
fn select_all_then_backspace_or_delete_empties_the_field() {
    for key in [Key::Backspace, Key::Delete] {
        let mut h = Harness::input("hej");
        h.focus();
        h.key(Key::SelectAll);
        h.key(key);
        assert_eq!(h.text(), "", "{key:?}");
    }
}

#[test]
fn shift_arrows_extend_and_backspace_deletes_the_selection() {
    let mut h = Harness::input("hello");
    h.focus();
    h.shift(Key::Left);
    h.shift(Key::Left);
    assert_eq!(h.state.selection(), Some((3, 5)));
    h.key(Key::Backspace);
    assert_eq!(h.text(), "hel");
    assert_eq!(h.state.caret, 3);
}

#[test]
fn shift_home_and_end_select_to_the_edges() {
    let mut h = Harness::input("abcdef");
    h.focus();
    h.key(Key::Left);
    h.key(Key::Left);
    h.shift(Key::Home);
    assert_eq!(h.state.selection(), Some((0, 4)));
    h.type_text("Z");
    assert_eq!(h.text(), "Zef");

    h.key(Key::Home);
    h.shift(Key::End);
    assert_eq!(h.state.selection(), Some((0, 3)));
}

#[test]
fn plain_arrows_collapse_the_selection_to_its_edge() {
    let mut h = Harness::input("hello");
    h.focus();
    h.key(Key::SelectAll);
    h.key(Key::Left);
    assert_eq!(h.state.selection(), None);
    assert_eq!(h.state.caret, 0);

    h.key(Key::SelectAll);
    h.key(Key::Right);
    assert_eq!(h.state.selection(), None);
    assert_eq!(h.state.caret, 5);
}

#[test]
fn a_click_clears_the_selection_and_escape_does_too() {
    let mut h = Harness::input("hello");
    h.focus();
    h.key(Key::SelectAll);
    let inner = h.inner();
    h.click(Vec2::new(inner.x + 1.0 * ADVANCE, inner.center().y));
    assert_eq!(h.state.selection(), None);

    h.key(Key::SelectAll);
    h.key(Key::Escape);
    assert_eq!(h.state.selection(), None);
    assert!(h.state.focused.is_none());
}

#[test]
fn a_selection_does_not_follow_focus_to_another_field() {
    let mut h = Harness::new(
        Node::panel()
            .with_style(Style::column().with_gap(4.0))
            .with_children([
                Node::text_input("f", "hello").with_style(field_style(40.0)),
                Node::text_input("g", "world").with_style(field_style(40.0)),
            ]),
    );
    h.focus();
    h.key(Key::SelectAll);
    let g = h.laid_out().rect("g").unwrap();
    h.click(g.center());
    assert_eq!(h.state.focused.as_deref(), Some("g"));
    assert_eq!(h.state.selection(), None);
    h.type_text("!");
    assert_eq!(h.document.find("g").unwrap().kind.text(), Some("world!"));
    assert_eq!(
        h.text(),
        "hello",
        "det gamla fältets markering raderar inget"
    );
}

#[test]
fn dragging_selects_from_the_press_to_the_pointer() {
    let mut h = Harness::input("abcdef");
    let inner = h.inner();
    let y = inner.center().y;
    h.press_at(Vec2::new(inner.x + 1.0 * ADVANCE, y), false);
    h.pointer(Pointer {
        position: Vec2::new(inner.x + 4.0 * ADVANCE, y),
        down: true,
        ..Default::default()
    });
    h.release_at(Vec2::new(inner.x + 4.0 * ADVANCE, y));
    assert_eq!(h.state.selection(), Some((1, 4)));
    assert_eq!(h.state.caret, 4);
}

#[test]
fn a_double_click_selects_the_word() {
    let mut h = Harness::input("hej på dig");
    let inner = h.inner();
    let at = Vec2::new(inner.x + 4.5 * ADVANCE, inner.center().y);
    h.click(at);
    h.press_at(at, true);
    h.release_at(at);
    assert_eq!(h.state.selection(), Some((4, 6)));
}

#[test]
fn a_double_click_in_a_secret_field_selects_everything() {
    let mut h = Harness::new(
        Node::text_input("f", "hej på dig")
            .secret()
            .with_style(field_style(40.0)),
    );
    let inner = h.inner();
    let at = Vec2::new(inner.x + 4.5 * ADVANCE, inner.center().y);
    h.click(at);
    h.press_at(at, true);
    h.release_at(at);
    assert_eq!(
        h.state.selection(),
        Some((0, 10)),
        "ordgränser skulle avslöja lösenordet"
    );
}

#[test]
fn the_selection_is_drawn_behind_the_text_over_the_selected_characters() {
    let mut h = Harness::input("abcdef");
    h.focus();
    h.key(Key::Home);
    h.key(Key::Right);
    h.shift(Key::Right);
    h.shift(Key::Right);
    let (text, _) = h.field_text();
    let highlights = h.highlights();
    assert_eq!(highlights.len(), 1, "{highlights:?}");
    let mark = highlights[0];
    let inner = h.inner();
    assert!(close(mark.x, inner.x + ADVANCE), "{mark:?}");
    assert!(close(mark.width, 2.0 * ADVANCE), "{mark:?}");
    assert!(
        close(mark.y, text.y) && close(mark.height, LINE),
        "{mark:?} {text:?}"
    );

    // Markeringen ritas före texten, annars täcker den bokstäverna.
    let commands = h.draw();
    let mark_at = commands
        .iter()
        .position(|(_, c)| matches!(c, Command::Rect { rect, .. } if *rect == mark))
        .unwrap();
    let text_at = commands
        .iter()
        .position(|(_, c)| matches!(c, Command::Text { text, .. } if text == "abcdef"))
        .unwrap();
    assert!(mark_at < text_at);
}

// ------------------------------------------------------------- placering

#[test]
fn a_single_line_field_centres_its_text_and_caret_vertically() {
    let mut h = Harness::input("abc");
    h.focus();
    let field = h.laid_out().rect("f").unwrap();
    let (text, _) = h.field_text();
    assert!(
        close(text.height, LINE),
        "textraden är en rad hög: {text:?}"
    );
    assert!(
        close(text.center().y, field.center().y),
        "{text:?} i {field:?}"
    );
    assert!(
        close(text.x, h.inner().x),
        "vänsterkanten följer utfyllnaden"
    );

    let caret = h.caret();
    assert!(
        close(caret.y, text.y) && close(caret.height, LINE),
        "{caret:?}"
    );
    assert!(close(caret.x, text.x + 3.0 * ADVANCE), "{caret:?}");
}

#[test]
fn a_field_shorter_than_its_padding_allows_still_centres_the_line() {
    // 24 px högt med 6 px utfyllnad lämnar 12 px – mindre än en rad.
    let mut h = Harness::new(Node::text_input("f", "abc").with_style(field_style(24.0)));
    h.focus();
    let field = h.laid_out().rect("f").unwrap();
    let (text, _) = h.field_text();
    assert!(
        close(text.center().y, field.center().y),
        "{text:?} i {field:?}"
    );
    let caret = h.caret();
    assert!(close(caret.center().y, field.center().y), "{caret:?}");
}

#[test]
fn a_long_line_scrolls_so_the_caret_stays_inside_and_is_clipped_to_the_field() {
    let mut h = Harness::input("");
    h.focus();
    h.type_text(&"x".repeat(60));
    let inner = h.inner();
    let caret = h.caret();
    assert!(
        caret.right() <= inner.right() + 0.01,
        "{caret:?} utanför {inner:?}"
    );
    assert!(caret.x >= inner.x, "{caret:?}");
    let (text, clip) = h.field_text();
    assert!(text.x < inner.x, "texten har rullat åt vänster: {text:?}");
    assert!(
        clip.x >= inner.x - 0.01 && clip.right() <= inner.right() + 0.01,
        "{clip:?}"
    );

    // Hem igen: texten rullar tillbaka.
    h.key(Key::Home);
    let (text, _) = h.field_text();
    assert!(close(text.x, inner.x), "{text:?}");
    // Och ett klick efter rullningen träffar rätt tecken.
    h.key(Key::End);
    let caret = h.caret();
    h.click(Vec2::new(caret.x - 2.0 * ADVANCE, inner.center().y));
    assert_eq!(h.state.caret, 58);
}

#[test]
fn an_unfocused_long_field_is_clipped_to_its_inner_area() {
    let h = Harness::input(&"x".repeat(60));
    let inner = h.inner();
    let (_, clip) = h.field_text();
    assert!(clip.right() <= inner.right() + 0.01, "{clip:?}");
}

// --------------------------------------------------------------- textruta

#[test]
fn a_click_in_a_text_area_picks_line_and_column() {
    let mut h = Harness::area("abc\ndefgh\nij");
    let inner = h.inner();
    h.click(Vec2::new(inner.x + 2.2 * ADVANCE, inner.y + 1.5 * LINE));
    assert_eq!(h.state.caret, 6, "rad två, efter \"de\"");
    // Till höger om en kort rad: radens slut.
    h.click(Vec2::new(inner.x + 8.0 * ADVANCE, inner.y + 2.5 * LINE));
    assert_eq!(h.state.caret, 12);
    // Under sista raden: sista raden.
    h.click(Vec2::new(inner.x + 1.0 * ADVANCE, inner.bottom() - 1.0));
    assert_eq!(h.state.caret, 11);
}

#[test]
fn up_and_down_move_between_lines_and_home_end_stay_on_the_line() {
    let mut h = Harness::area("abc\ndefgh\nij");
    let inner = h.inner();
    h.click(Vec2::new(inner.x + 2.0 * ADVANCE, inner.y + 0.5 * LINE));
    assert_eq!(h.state.caret, 2);
    h.key(Key::Down);
    assert_eq!(h.state.caret, 6);
    h.key(Key::Down);
    assert_eq!(h.state.caret, 12, "kortare rad: dess slut");
    h.key(Key::Up);
    h.key(Key::Up);
    h.key(Key::Up);
    assert_eq!(h.state.caret, 0, "upp från första raden: början");

    h.key(Key::Down);
    h.key(Key::End);
    assert_eq!(h.state.caret, 9);
    h.shift(Key::Home);
    assert_eq!(h.state.selection(), Some((4, 9)));
}

#[test]
fn a_selection_over_two_lines_draws_one_band_per_line() {
    let mut h = Harness::area("abc\ndefgh");
    h.focus();
    h.key(Key::SelectAll);
    let mut bands = h.highlights();
    bands.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(bands.len(), 2, "{bands:?}");
    let inner = h.inner();
    assert!(close(bands[0].y, inner.y) && close(bands[0].height, LINE));
    assert!(close(bands[1].y, inner.y + LINE));
    assert!(close(bands[1].width, 5.0 * ADVANCE), "{:?}", bands[1]);
    assert!(bands[0].width >= 3.0 * ADVANCE, "{:?}", bands[0]);
}

#[test]
fn a_text_area_starts_its_first_line_at_the_padding_and_caret_is_one_line_high() {
    let mut h = Harness::area("abc\nde");
    h.focus();
    h.key(Key::Down);
    let inner = h.inner();
    let (text, _) = h.field_text();
    assert!(
        close(text.y, inner.y) && close(text.x, inner.x),
        "{text:?} {inner:?}"
    );
    let caret = h.caret();
    assert!(
        close(caret.y, inner.y + LINE) && close(caret.height, LINE),
        "{caret:?}"
    );
}

#[test]
fn a_text_area_scrolls_down_to_keep_the_caret_visible() {
    let mut h = Harness::area("");
    h.focus();
    for i in 0..8 {
        if i > 0 {
            h.key(Key::Enter);
        }
        h.type_text(&format!("rad {i}"));
    }
    let inner = h.inner();
    let caret = h.caret();
    assert!(
        caret.bottom() <= inner.bottom() + 0.01,
        "{caret:?} under {inner:?}"
    );
    assert!(caret.y >= inner.y - 0.01);
    h.key(Key::SelectAll);
    h.key(Key::Left);
    let caret = h.caret();
    assert!(close(caret.y, inner.y), "tillbaka överst: {caret:?}");
}

// ------------------------------------------------------------ sifferfält

#[test]
fn a_number_field_shows_its_select_all_as_a_selection() {
    let mut h = Harness::new(Node::number("f", 1.5, 0.05).with_style(field_style(40.0)));
    let rect = h.laid_out().rect("f").unwrap();
    h.click(rect.center());
    assert_eq!(h.state.selection(), Some((0, 4)), "\"1.50\" är markerat");
    assert_eq!(h.highlights().len(), 1);
    h.type_text("7");
    h.key(Key::Enter);
    match h.document.find("f").unwrap().kind {
        Kind::NumberField { value, .. } => assert!((value - 7.0).abs() < 1e-9),
        _ => unreachable!(),
    }
}
