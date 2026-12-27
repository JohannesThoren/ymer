//! Goes through a whole project in the editor, without a window: every scene with
//! every entity, every UI file with every node, every image, the game module, the
//! mods, Code mode and Play. Prints what was loaded and writes PNG files.
//!
//!     cargo run -p ymer-editor --example project_tour -- <project> <out dir> [game.wasm] [mod dir]...
//!
//! With `game.wasm` nothing is built. The project itself is never written: with mod
//! folders it is copied (its game directories only) to a temporary project first,
//! with the mods in `mods/`. Everything is clicked as a user would; the tour stops
//! with an error at the first file, entity or node that cannot be shown.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, ensure};
use ymer_editor::gui::{EditorGui, EditorState, Mode, PlayState, Preview, SoftRenderer};
use ymer_editor::project::Project;
use ymer_runtime::launch::LaunchArgs;
use ymer_ui::{MonospaceMetrics, Vec2};

const SIZE: (u32, u32) = (1280, 800);
const OFF: Vec2 = Vec2::new(-1.0, -1.0);
/// Images worth a picture of their own: a few of each kind is enough.
const IMAGE_SHOTS: [&str; 6] = [
    "assets/art/root_wall.png",
    "assets/art/root_stair.png",
    "assets/art/barkguard.png",
    "assets/art/wall_root.png",
    "assets/art/ui/icon/ashseed.png",
    "assets/platform/3ds/art/barkguard.png",
];

struct Tour {
    gui: EditorGui,
    renderer: SoftRenderer,
    out: PathBuf,
}

impl Tour {
    fn new(project: &Path, wasm: Option<&Path>, out: &Path) -> Result<Self> {
        let mut state = EditorState::open(Project::open(project)?)?;
        if let Some(wasm) = wasm {
            state.set_module_override(wasm);
        }
        Ok(Self {
            gui: EditorGui::new(state),
            renderer: SoftRenderer::new()?,
            out: out.to_path_buf(),
        })
    }

    fn draw(&mut self) -> Result<image::RgbaImage> {
        self.renderer.render_gui(&mut self.gui, SIZE.0, SIZE.1, OFF)
    }

    fn shot(&mut self, name: &str) -> Result<()> {
        let path = self.out.join(format!("editor_{name}.png"));
        self.draw()?.save(&path)?;
        println!("    {}", path.display());
        Ok(())
    }

    fn size() -> Vec2 {
        Vec2::new(SIZE.0 as f32, SIZE.1 as f32)
    }

    /// Clicks the node `id`, scrolling the left panels to it first.
    fn click(&mut self, id: &str) -> Result<()> {
        let text = MonospaceMetrics::default();
        for _ in 0..400 {
            let laid_out = self.gui.layout(Self::size(), &text);
            let placed = laid_out.placed(id).with_context(|| format!("no {id}"))?;
            let (rect, seen) = (placed.rect, placed.rect.intersect(placed.clip));
            if seen.height >= rect.height - 0.5 {
                self.gui.click_at(seen.center(), Self::size(), &text);
                return Ok(());
            }
            let list = placed.clip;
            let down = if rect.y < list.y { -60.0 } else { 60.0 };
            self.gui.wheel(list.center(), down, Self::size(), &text);
        }
        Err(anyhow!("{id} cannot be scrolled into view"))
    }

    fn status(&self) -> String {
        self.gui.state().status().to_string()
    }

    fn scenes(&mut self) -> Result<()> {
        let scenes = self.gui.state().files().scenes.clone();
        println!("\nScenes ({}):", scenes.len());
        for path in scenes {
            self.click(&format!("scene:{path}"))?;
            ensure!(self.gui.state().scene_path() == path, "{}", self.status());
            println!("  {path}");
            self.shot(&format!("scen_{}", slug(&path)))?;
            for index in 0..self.gui.state().entities().len() {
                self.click(&format!("entity:{index}"))?;
                let state = self.gui.state();
                ensure!(state.selected() == Some(index), "entity {index}");
                let components = state.entity_component_names(index);
                let label = state.entities()[index].label();
                println!("    {label}: {}", components.join(", "));
                ensure!(!state.scene_rows().is_empty(), "{label} has no rows");
                self.shot(&format!("scen_{}_{}", slug(&path), slug(&label)))?;
            }
        }
        Ok(())
    }

    fn uis(&mut self) -> Result<()> {
        let uis = self.gui.state().files().uis.clone();
        println!("\nUI files ({}):", uis.len());
        for path in uis {
            self.click(&format!("ui:{path}"))?;
            let Some(Preview::Ui(ui)) = self.gui.state().preview() else {
                return Err(anyhow!("{path}: {}", self.status()));
            };
            let nodes = ui.nodes.len();
            println!("  {path}: {nodes} nodes");
            for index in 0..nodes {
                self.click(&format!("ui_node:{index}"))?;
                self.draw()?;
                let state = self.gui.state_mut();
                let framed = state.selection_outline(600, 600).is_some();
                let Some(Preview::Ui(ui)) = state.preview() else {
                    return Err(anyhow!("{path}: the preview closed"));
                };
                ensure!(ui.selected == Some(index), "{path}: node {index}");
                if !framed {
                    println!("    no area on screen: {}", ui.nodes[index].label());
                }
            }
            self.click("ui_node:0")?;
            self.shot(&format!("ui_{}", slug(&path)))?;
        }
        Ok(())
    }

    fn images(&mut self) -> Result<()> {
        let images = self.gui.state().files().images.clone();
        println!("\nImages ({}):", images.len());
        for path in &images {
            self.gui
                .state_mut()
                .open_image(path)
                .map_err(anyhow::Error::msg)?;
            self.gui.state_mut().render_viewport(300, 300)?;
        }
        for path in IMAGE_SHOTS {
            if images.iter().any(|i| i == path) {
                self.click(&format!("image:{path}"))?;
                self.shot(&format!("bild_{}", slug(path)))?;
            }
        }
        self.click("preview_close")
    }

    fn module(&mut self) -> Result<()> {
        self.click("reload_code")?;
        println!("\nGame module: {}", self.status());
        let state = self.gui.state();
        let schema = state
            .module_schema()
            .ok_or_else(|| anyhow!("{}", state.status()))?;
        let names = |list: Vec<&str>| list.join(", ");
        println!(
            "  components: {}\n  systems: {}",
            names(schema.components.iter().map(|c| c.name.as_str()).collect()),
            names(schema.systems.iter().map(|s| s.name.as_str()).collect())
        );
        // Every system with a source can be jumped to.
        let systems: Vec<String> = schema.systems.iter().map(|s| s.name.clone()).collect();
        self.gui.state_mut().deselect();
        self.gui.rebuild();
        self.shot("modul")?;
        for name in &systems {
            self.gui.jump_to_system(name);
            if self.gui.mode() != Mode::Code {
                println!("  {}", self.status());
            }
            self.gui.set_mode(Mode::Scene);
        }
        if let Some(name) = systems.first() {
            self.gui.jump_to_system(name);
            self.gui.set_mode(Mode::Code);
            // The first frame tells the text view its size.
            self.draw()?;
            self.shot("kod")?;
            self.gui.set_mode(Mode::Scene);
        }
        for m in self.gui.state().files().mods.clone() {
            self.click(&format!("mod:{}", m.id))?;
            println!("  {}", self.status());
            self.shot(&format!("mod_{}", slug(&m.id)))?;
        }
        Ok(())
    }

    /// Plays with the launch arguments `args` and shows the paused world with an
    /// entity that has `component` selected.
    fn play(&mut self, name: &str, args: &[(&str, &str)], component: &str) -> Result<()> {
        self.gui.state_mut().play();
        ensure!(
            self.gui.state().play_state() == PlayState::Playing,
            "{}",
            self.status()
        );
        let mut launch = LaunchArgs::default();
        for (key, value) in args {
            launch.set(key, *value).map_err(|e| anyhow!("{e}"))?;
        }
        if let Some(runtime) = self.gui.state_mut().runtime_mut() {
            runtime.set_launch_args(launch);
        }
        self.draw()?;
        let start = Instant::now();
        for _ in 0..30 {
            self.gui.state_mut().step(1.0 / 60.0);
        }
        let stepped = start.elapsed() / 30;
        let start = Instant::now();
        for _ in 0..5 {
            self.draw()?;
        }
        let drawn = start.elapsed() / 5;
        let start = Instant::now();
        self.gui.state_mut().render_viewport(694, 706)?;
        let view = start.elapsed();
        self.shot(&format!("play_{name}"))?;
        ensure!(
            self.gui.state().play_state() == PlayState::Playing,
            "{}",
            self.status()
        );
        self.gui.state_mut().pause();
        self.gui.state_mut().set_live_component(component);
        let list = self.gui.state().live_list();
        println!(
            "  Play {name}: {} entities, {} with {component}; a step {stepped:?}, a frame {drawn:?} \
             ({view:?} of it the view)",
            list.total, list.matched
        );
        if let Some(first) = list.rows.first() {
            self.gui.state_mut().select_live(first.entity);
        }
        self.shot(&format!("play_{name}_pausad"))?;
        self.gui.state_mut().stop();
        Ok(())
    }
}

/// `scenes/platform/3ds/run.scene` as `3ds_run`.
fn slug(path: &str) -> String {
    let rest = path.split_once('/').map_or(path, |(_, rest)| rest);
    let rest = rest.strip_prefix("platform/").unwrap_or(rest);
    let stem = rest.rsplit_once('.').map_or(rest, |(stem, _)| stem);
    stem.replace(['/', ' '], "_").to_lowercase()
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [root, out, rest @ ..] = args.as_slice() else {
        return Err(anyhow!(
            "usage: project_tour <project> <out dir> [game.wasm] [mod dir]..."
        ));
    };
    std::fs::create_dir_all(out)?;
    let wasm = rest.first().map(PathBuf::as_path);
    let mut tour = Tour::new(root, wasm, out)?;
    println!("{}: {}", tour.gui.state().project().name, tour.status());
    // Before the module is loaded, as when the project has just been opened.
    tour.shot("oppnad")?;
    tour.module()?;
    tour.scenes()?;
    tour.uis()?;
    tour.images()?;
    println!("\nPlay:");
    tour.play("meny", &[], "Ui")?;
    let run = [("run", "on"), ("seed", "7"), ("spawn", "brute@2.5,0.5")];
    tour.play("run", &run, "Monster")?;

    let under = [("run", "on"), ("seed", "7"), ("under", "on")];
    tour.play("underasken", &under, "Monster")?;

    let mods = rest.get(1..).unwrap_or(&[]);
    if !mods.is_empty() {
        let project = Project::open(root)?;
        let temp = tempfile::tempdir()?;
        for dir in [&project.scenes_dir, &project.textures_dir] {
            copy_dir(&root.join(dir), &temp.path().join(dir))?;
        }
        for file in ["project.ymer", "game.ron"] {
            if root.join(file).is_file() {
                std::fs::copy(root.join(file), temp.path().join(file))?;
            }
        }
        for dir in mods {
            let name = dir.file_name().context("a mod folder has a name")?;
            copy_dir(dir, &temp.path().join("mods").join(name))?;
        }
        println!("\nWith mods:");
        let mut tour = Tour::new(temp.path(), wasm, out)?;
        for m in tour.gui.state().files().mods.clone() {
            tour.click(&format!("mod:{}", m.id))?;
            println!("  {}", tour.status());
            tour.shot(&format!("mod_{}", slug(&m.id)))?;
        }
        tour.play("med_mod", &run, "Monster")?;
    }
    Ok(())
}
