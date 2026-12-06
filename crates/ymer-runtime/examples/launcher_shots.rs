//! Renderar launcherns skärmar till PNG utan fönster och utan GPU.
//!
//!     cargo run -p ymer-runtime --example launcher_shots -- ut-mapp
//!
//! Layouten, hovertillståndet och ritlistan är exakt spelets (`run_ui_frame`); bara sista steget
//! – att färglägga pixlarna – görs här på CPU:n i stället för av wgpu, så att det går att köra
//! där det inte finns något grafikkort. Kanterna och texten kan därför se något annorlunda ut
//! än på skärmen.

use bevy_ecs::prelude::*;
use ymer_core::Input;
use ymer_runtime::doc_host::run_ui_frame;
use ymer_runtime::launcher::{
    Launcher, LauncherConfig, LauncherState, ModEntry, ModSupport, Screen,
};
use ymer_runtime::settings::Settings;
use ymer_ui::prelude::*;
use ymer_ui::{Command, DrawList, FontAtlas};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

struct Canvas {
    pixels: Vec<f32>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            pixels: vec![0.0; (WIDTH * HEIGHT * 4) as usize],
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 {
            return;
        }
        let a = (color.a * coverage).clamp(0.0, 1.0);
        let i = ((y as u32 * WIDTH + x as u32) * 4) as usize;
        for (k, c) in [color.r, color.g, color.b].into_iter().enumerate() {
            self.pixels[i + k] = c * a + self.pixels[i + k] * (1.0 - a);
        }
        self.pixels[i + 3] = 1.0;
    }

    fn rect(&mut self, rect: Rect, color: Color, radius: f32, clip: Rect) {
        let visible = rect.intersect(clip);
        if visible.is_empty() {
            return;
        }
        let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
        let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        let (hx, hy) = (rect.width / 2.0 - r, rect.height / 2.0 - r);
        for y in visible.y.floor() as i32..(visible.y + visible.height).ceil() as i32 {
            for x in visible.x.floor() as i32..(visible.x + visible.width).ceil() as i32 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                // Avstånd till den rundade rektangeln; en pixels kantutjämning.
                let dx = (px - cx).abs() - hx;
                let dy = (py - cy).abs() - hy;
                let dist =
                    (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r;
                let coverage = (0.5 - dist).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.blend(x, y, color, coverage);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        atlas: &mut FontAtlas,
        rect: Rect,
        text: &str,
        size: f32,
        color: Color,
        align: TextAlign,
        clip: Rect,
    ) {
        let ascent = atlas.ascent(size);
        let line_height = atlas.measure("M", size).y;
        let centered = align == TextAlign::Center;
        let middle = centered || align == TextAlign::Middle;
        let mut pen_y = rect.y + ascent;
        if middle {
            let lines = text.split('\n').count() as f32;
            pen_y += ((rect.height - line_height * lines) / 2.0).max(0.0);
        }
        for line in text.split('\n') {
            let mut pen_x = rect.x;
            if centered {
                pen_x += ((rect.width - atlas.measure(line, size).x) / 2.0).max(0.0);
            }
            for ch in line.chars() {
                let Some(glyph) = atlas.glyph(ch, size) else {
                    continue;
                };
                let (aw, _) = atlas.size();
                for gy in 0..glyph.atlas.height as i32 {
                    for gx in 0..glyph.atlas.width as i32 {
                        let sx = glyph.atlas.x as i32 + gx;
                        let sy = glyph.atlas.y as i32 + gy;
                        let coverage =
                            atlas.pixels()[(sy as u32 * aw + sx as u32) as usize] as f32 / 255.0;
                        let x = (pen_x + glyph.offset.x).round() as i32 + gx;
                        let y = (pen_y + glyph.offset.y).round() as i32 + gy;
                        if clip.contains(Vec2::new(x as f32, y as f32)) {
                            self.blend(x, y, color, coverage);
                        }
                    }
                }
                pen_x += glyph.advance;
            }
            pen_y += line_height;
        }
    }

    fn draw(&mut self, list: &DrawList, atlas: &mut FontAtlas) {
        for item in &list.commands {
            match &item.command {
                Command::Rect {
                    rect,
                    color,
                    radius,
                } => self.rect(*rect, *color, *radius, item.clip),
                Command::Text {
                    rect,
                    text,
                    size,
                    color,
                    align,
                } => self.text(atlas, *rect, text, *size, *color, *align, item.clip),
                Command::Image { .. } | Command::ImagePart { .. } => {}
            }
        }
    }

    fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let bytes: Vec<u8> = self
            .pixels
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        image::RgbaImage::from_raw(WIDTH, HEIGHT, bytes)
            .ok_or_else(|| anyhow::anyhow!("fel bildstorlek"))?
            .save(path)?;
        Ok(())
    }
}

fn main() -> anyhow::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or(".".into()));
    std::fs::create_dir_all(&dir)?;
    let font = include_bytes!("../../../assets/fonts/DejaVuSans.ttf").to_vec();
    let mut atlas = FontAtlas::from_font_bytes(font, 1024, 1024).map_err(anyhow::Error::msg)?;

    let mods = ModSupport {
        entries: vec![
            ModEntry {
                id: "slimes".into(),
                name: "Fler slemmonster".into(),
                enabled: true,
                error: None,
            },
            ModEntry {
                id: "hardmode".into(),
                name: "Svårare fiender".into(),
                enabled: false,
                error: None,
            },
            ModEntry {
                id: "retro".into(),
                name: "Retro-färgpalett".into(),
                enabled: false,
                error: None,
            },
        ],
        can_add: false,
    };
    // Ett trasigt paket visas också, med felet.
    let mut mods = mods;
    mods.entries.push(ModEntry {
        id: "trasig.pak".into(),
        name: "trasig.pak".into(),
        enabled: false,
        error: Some("saknar mod.json".into()),
    });
    // (namn, skärm, har mods, pekare, öppen dropdown)
    type Shot = (
        &'static str,
        Screen,
        bool,
        Option<Vec2>,
        Option<&'static str>,
    );
    let shots: [Shot; 5] = [
        (
            "1-main",
            Screen::Main,
            true,
            Some(Vec2::new(640.0, 354.0)),
            None,
        ),
        ("2-settings", Screen::Settings, true, None, None),
        (
            "3-settings-dropdown",
            Screen::Settings,
            true,
            None,
            Some("set.res"),
        ),
        ("4-mods", Screen::Mods, true, None, None),
        ("5-main-no-mods", Screen::Main, false, None, None),
    ];

    for (name, screen, has_mods, hover, open) in shots {
        let mut world = World::new();
        world.insert_resource(Input::default());
        let config = LauncherConfig {
            title: "Askr".into(),
            mods: has_mods.then(|| mods.clone()),
            ..Default::default()
        };
        let mut state = LauncherState::new(config, Settings::default());
        state.screen = screen;
        world.insert_resource(state);

        let mut view = Launcher::new(Box::new(ymer_runtime::doc_host::NoView));
        let mut ui = State::default();
        ui.open = open.map(String::from);
        let viewport = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
        let pointer = Pointer {
            position: hover.unwrap_or(Vec2::new(-10.0, -10.0)),
            ..Default::default()
        };
        let mut list = None;
        for _ in 0..3 {
            list = run_ui_frame(&mut view, &mut ui, &mut world, viewport, pointer, &atlas);
        }
        let mut canvas = Canvas::new();
        canvas.draw(&list.expect("ritlista"), &mut atlas);
        let path = dir.join(format!("launcher-{name}.png"));
        canvas.save(&path)?;
        println!("{}", path.display());
    }
    Ok(())
}
