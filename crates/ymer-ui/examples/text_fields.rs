//! Textfält i bruk, ritade till en PNG.
//!
//!     cargo run -p ymer-ui --example text_fields -- ut.png [typsnitt.ttf] [scen]
//!
//! Scenen är `klick` (markören mitt i ett ord), `markering` (ett ord draget
//! markerat), `lang` (Ctrl+A i det långa fältet, som rullat till slutet) eller
//! `ruta` (en markering över två rader i textrutan).

use ymer_ui::prelude::*;
use ymer_ui::{FontAtlas, Input, Key, LaidOut, draw_with};

#[path = "common/canvas.rs"]
mod canvas;
use canvas::Canvas;

const WIDTH: u32 = 460;
const HEIGHT: u32 = 250;

const PANEL: Color = Color::rgba(0.16, 0.18, 0.23, 1.0);
const FIELD: Color = Color::rgb(0.11, 0.12, 0.16);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let output = args.next().unwrap_or("text_fields.png".to_string());
    let font_path = args
        .next()
        .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".to_string());
    let scen = args.next().unwrap_or("klick".to_string());

    let mut atlas = FontAtlas::from_font_bytes(std::fs::read(&font_path)?, 512, 512)?;
    let mut document = falt();
    let viewport = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
    let mut ui = Ui {
        document: &mut document,
        laid_out: layout(&falt(), viewport, &atlas),
        state: State::default(),
        atlas: &atlas,
    };

    let namn = ui.laid_out.placed("namn").unwrap().inner;
    let at = |prefix: &str| Vec2::new(namn.x + atlas.measure(prefix, 18.0).x, namn.center().y);
    match scen.as_str() {
        // Klicka mitt i ordet "Askr": markören ska hamna där, inte sist.
        "klick" => ui.click(at("Ymer och As")),
        // Dra över "och".
        "markering" => {
            let (from, to) = (at("Ymer "), at("Ymer och"));
            ui.pointer(from, true, true, false);
            ui.pointer(to, true, false, false);
            ui.pointer(to, false, false, true);
        }
        // Ctrl+A i det långa fältet: allt markeras, och fältet har rullat
        // till slutet där markören står.
        "lang" => {
            let lang = ui.laid_out.rect("lang").unwrap();
            ui.click(Vec2::new(lang.right() - 12.0, lang.center().y));
            ui.keys(vec![Key::End, Key::SelectAll], false);
        }
        // Från "raden" på första raden till "andra" på den andra, med skift.
        "ruta" => {
            let ruta = ui.laid_out.placed("anteckning").unwrap().inner;
            let x = ruta.x + atlas.measure("Första ", 16.0).x;
            ui.click(Vec2::new(x, ruta.y + 4.0));
            ui.keys(vec![Key::Down, Key::Right], true);
        }
        other => return Err(format!("okänd scen: {other}").into()),
    }
    let state = ui.state;

    let laid_out = layout(&document, viewport, &atlas);
    let commands = draw_with(&document, &laid_out, &state, &atlas);
    let mut canvas = Canvas::new(WIDTH, HEIGHT, Color::rgb(0.09, 0.10, 0.13));
    canvas.run(&commands, &mut atlas);
    canvas.save(&output)?;
    println!("{} ritkommandon -> {output}", commands.len());
    Ok(())
}

/// Matar gränssnittet med samma mätning som layouten, så att klicken
/// träffar rätt tecken.
struct Ui<'a> {
    document: &'a mut Document,
    laid_out: LaidOut,
    state: State,
    atlas: &'a FontAtlas,
}

impl Ui<'_> {
    fn feed(&mut self, input: Input) {
        self.state
            .update_measured(self.document, &self.laid_out, &input, self.atlas);
    }

    fn pointer(&mut self, position: Vec2, down: bool, pressed: bool, released: bool) {
        self.feed(Input::from_pointer(Pointer {
            position,
            down,
            pressed,
            released,
            ..Default::default()
        }));
    }

    fn click(&mut self, at: Vec2) {
        self.pointer(at, true, true, false);
        self.pointer(at, false, false, true);
    }

    fn keys(&mut self, keys: Vec<Key>, shift: bool) {
        self.feed(Input {
            keys,
            shift,
            ..Default::default()
        });
    }
}

fn falt() -> Document {
    let stil = || {
        Style::default()
            .with_size(Size::Fill, Size::Fixed(34.0))
            .with_padding(Edges::symmetric(10.0, 6.0))
            .with_background(FIELD)
            .with_radius(4.0)
            .with_font_size(18.0)
    };
    Document::new(
        Node::panel()
            .with_style(Style::stack().with_size(Size::Fill, Size::Fill))
            .with_child(
                Node::panel()
                    .with_style(
                        Style::column()
                            .with_size(Size::Fixed(420.0), Size::Fixed(220.0))
                            .with_anchor(Anchor::Center)
                            .with_padding(Edges::all(16.0))
                            .with_gap(12.0)
                            .with_background(PANEL)
                            .with_radius(8.0),
                    )
                    .with_children([
                        Node::text_input("namn", "Ymer och Askr").with_style(stil()),
                        Node::text_input(
                            "lang",
                            "En mycket lång rad som inte får plats i fältet alls",
                        )
                        .with_style(stil()),
                        Node::text_area("anteckning", "Första raden\nandra raden", 3).with_style(
                            stil()
                                .with_size(Size::Fill, Size::Fixed(70.0))
                                .with_padding(Edges::all(8.0))
                                .with_font_size(16.0),
                        ),
                    ]),
            ),
    )
}
