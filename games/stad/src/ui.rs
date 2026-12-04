//! Spelets gränssnitt: HUD på toppen, byggpalett till vänster och en
//! panel för den markerade byggnaden. Byggt på `ymer-ui`.
//!
//! Siffrorna kommer ur `Stadskassa`, som skriptet fyller i. UI:t räknar
//! alltså aldrig ut något själv – ändras en regel i `ekonomi.ts` följer
//! HUD:en med utan att den här filen rörs.

use bevy_ecs::prelude::*;
use ymer_runtime::doc_host::DocumentView;
use ymer_ui::prelude::*;

use crate::{Byggnad, Kind, Val, kassa};

/// Vad spelaren bad om i UI:t och som spelet måste verkställa efteråt.
/// Rivning sker i spelloopen, inte mitt i ritandet.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct UiKommando {
    pub riv: Option<crate::Tile>,
}

const PANEL: Color = Color::rgba(0.09, 0.10, 0.13, 0.92);
const SVAG: Color = Color::rgb(0.62, 0.64, 0.70);
const RODSVAG: Color = Color::rgb(0.78, 0.47, 0.43);

pub struct StadUi;

fn etikett(text: impl Into<String>, color: Color, size: f32) -> Node {
    Node::label(text).with_style(Style::default().with_color(color).with_font_size(size))
}

fn nyckeltal(namn: &str, varde: String) -> Node {
    Node::panel()
        .with_style(Style::column())
        .with_child(etikett(namn, SVAG, 12.0))
        .with_child(etikett(varde, Color::rgb(0.95, 0.95, 0.97), 15.0))
}

impl DocumentView for StadUi {
    fn document(&mut self, world: &mut World) -> Option<Document> {
        let k = kassa(world);
        let val = world.resource::<Val>().clone();
        let antal = world.query::<&Byggnad>().iter(world).count();
        let markerad = val
            .markerad
            .and_then(|tile| crate::byggnad_pa(world, tile).map(|(_, b)| (tile, b)));

        let hud = Node::panel()
            .with_style(
                Style::row()
                    .with_gap(18.0)
                    .with_padding(Edges::symmetric(10.0, 6.0))
                    .with_background(PANEL)
                    .with_size(Size::Fill, Size::Auto)
                    .with_anchor(Anchor::TopLeft),
            )
            .with_child(etikett("Staden", Color::rgb(1.0, 1.0, 1.0), 18.0))
            .with_child(nyckeltal("Guld", format!("{:.0}", k.guld)))
            .with_child(nyckeltal(
                "Invånare",
                format!("{:.0} / {}", k.invanare.floor(), k.platser),
            ))
            .with_child(nyckeltal("Jobb", format!("{} / {}", k.sysselsatta, k.jobb)))
            .with_child(nyckeltal("Inkomst", format!("{:.1} guld/s", k.inkomst)))
            .with_child(etikett(format!("{antal} byggnader"), SVAG, 12.0));

        let mut palett = Node::panel()
            .with_style(
                Style::column()
                    .with_gap(6.0)
                    .with_padding(Edges::all(10.0))
                    .with_background(PANEL)
                    .with_size(Size::Fixed(230.0), Size::Auto)
                    .with_anchor(Anchor::CenterLeft),
            )
            .with_child(etikett("Bygg", Color::rgb(1.0, 1.0, 1.0), 14.0));
        for (i, kind) in Kind::ALL.into_iter().enumerate() {
            let har_rad = k.guld >= kind.kostnad();
            let markering = if kind == val.vald { "▶ " } else { "" };
            // Går att välja även utan råd, så att man kan läsa beskrivningen.
            palett = palett
                .with_child(Node::button(
                    format!("bygg:{i}"),
                    format!("{markering}{}  –  {:.0} guld", kind.namn(), kind.kostnad()),
                ))
                .with_child(etikett(
                    kind.beskrivning(),
                    if har_rad { SVAG } else { RODSVAG },
                    12.0,
                ));
        }
        palett = palett.with_child(etikett(
            "Klicka på marken för att bygga. Klicka på ett hus för att markera det. Reglerna ligger i scripts/ekonomi.ts.",
            SVAG,
            11.0,
        ));

        let status = Node::panel()
            .with_style(
                Style::row()
                    .with_padding(Edges::symmetric(10.0, 4.0))
                    .with_background(PANEL)
                    .with_size(Size::Fill, Size::Auto)
                    .with_anchor(Anchor::BottomLeft),
            )
            .with_child(etikett(val.status.clone(), SVAG, 12.0));

        let mut barn = vec![hud, palett, status];
        if let Some((tile, b)) = markerad {
            let andel = if b.jobb == 0 {
                0.0
            } else {
                b.inkomst * b.bemanning as f32 / b.jobb as f32
            };
            // Siffrorna är skriptets, inte Rusts.
            barn.push(
                Node::panel()
                    .with_style(
                        Style::column()
                            .with_gap(4.0)
                            .with_padding(Edges::all(10.0))
                            .with_background(PANEL)
                            .with_size(Size::Fixed(250.0), Size::Auto)
                            .with_anchor(Anchor::BottomRight)
                            .with_offset(Vec2::new(-16.0, -48.0)),
                    )
                    .with_child(etikett(b.kind.namn(), Color::rgb(1.0, 1.0, 1.0), 16.0))
                    .with_child(etikett(format!("Ruta {}, {}", tile.0, tile.1), SVAG, 12.0))
                    .with_child(Node::label(format!("Platser: {}", b.platser)))
                    .with_child(Node::label(format!("Jobb: {} / {}", b.bemanning, b.jobb)))
                    .with_child(Node::label(format!(
                        "Inkomst: {andel:.1} av {:.1} guld/s",
                        b.inkomst
                    )))
                    .with_child(
                        Node::panel()
                            .with_style(Style::row().with_gap(8.0))
                            .with_child(Node::button(
                                "riv",
                                format!("Riv (+{:.0} guld)", b.kind.kostnad() * 0.5),
                            ))
                            .with_child(Node::button("stang", "Stäng")),
                    ),
            );
        }

        Some(Document::new(
            Node::panel()
                .with_style(
                    Style::stack()
                        .with_size(Size::Fill, Size::Fill)
                        .without_hit_test(),
                )
                .with_children(barn),
        ))
    }

    fn handle(&mut self, world: &mut World, events: &Events) {
        let mut riv = None;
        {
            let mut val = world.resource_mut::<Val>();
            for (i, kind) in Kind::ALL.into_iter().enumerate() {
                if events.was_clicked(&format!("bygg:{i}")) {
                    val.vald = kind;
                }
            }
            if events.was_clicked("stang") {
                val.markerad = None;
            }
            if events.was_clicked("riv") {
                riv = val.markerad;
            }
        }
        world.insert_resource(UiKommando { riv });
    }
}
