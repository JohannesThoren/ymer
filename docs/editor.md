# Editor

**Status:** the editor starts in its own window (`ymer-editor`, `ymer edit`,
see [Starting the editor](#starting-the-editor)). It has the scene, inspector,
Code and Play parts described below; gizmos and some panels of the Ymer 1 editor
(which remains on the `ymer-1` branch) are not back yet. `ymer-editor` is also
the `project.ymer` file (`Project`), the `ymer` command line tool and export.
The window itself has not been tried on a real display yet (the development
machine has none); everything it does goes through the tested headless layer.

## `project.ymer`

A Ymer project is a directory with `project.ymer` in its root. Ymer generates the
file (`ymer new`, `ymer init`); nobody writes it by hand. It belongs to the
editor: the runtime never reads it, and it is not included in an export.

```ron
Project(
    format: 1,
    name: "Example",
    ymer_version: "0.1.0",
    start_scene: "scenes/main.scene",
    scenes_dir: "scenes",
    textures_dir: "textures",
    prefabs_dir: "prefabs",
    game: Some(Game(
        module: "build/game.wasm",
    )),
)
```

- `format` is the version of the file. `Project::open` refuses a newer format
  with a clear error, and an unsupported one too.
- `start_scene`, the three directories and `game.module` must be relative paths
  that use `/` and stay inside the project (no `..`, no `:`, no leading `/`).
- `game.module` is the path of the game module, relative to the project root. At
  export, only its file name is used: the module is stored in the archive under
  that name, and `game.ron` points to it. Build (in the editor) and export copy
  the `.wasm` cargo produced to this path, so the file the project names always
  holds the last successful build.
- **The module's crate** (`Project::module_crate_dir`): when `game.module` lies
  directly in a directory named `build`, the cargo package is that directory's
  parent; otherwise it is the project root. `build/game.wasm` (what `ymer new`
  writes) is built from the root; `module/build/askr_module.wasm` is built from
  `module/`, so a game whose root `Cargo.toml` belongs to something else keeps
  its module in its own directory (with its own `[workspace]`). Build, Play,
  Reload code and export run cargo there, and the Code section lists that
  crate's `src/`. "Create game module" writes the scaffold into the same
  directory.
- **`game.ron` template:** a `game.ron` in the project root (optional) is the
  template for the manifest export and Play write (`Project::export_manifest`):
  its presentation fields (`window`, `texture_filter`, `clear_color`,
  `ui_font`, `net`) are kept, while `name`, `module` and `start_scene` always
  come from `project.ymer`. Without one the manifest is `game_manifest()`
  (defaults). A broken template is an error that names the file.
- `Project` API: `create(root, name)` (the directory must not exist or be empty),
  `init(root)` (adds only `project.ymer` to an existing directory, never
  overwrites), `open(root)`, `save()`, `module_file()`, `module_crate_dir()`,
  `game_manifest()` (from `project.ymer` alone) and `export_manifest()` (what
  export and Play write as `game.ron`).

#### Format versions

`format` changes only when an older editor would read a newer file wrongly
(a field removed, renamed or given another meaning). Rules derived from the
existing fields, such as the module crate above, and optional files beside
`project.ymer`, such as the `game.ron` template, do not change it. A new optional
field would have to be added with a default and left out when unset, so files
without it stay format 1. The current format is `1`.

`ymer new` also creates the three directories and an empty `scenes/main.scene`.
It does not create a `Cargo.toml` or any module code; see
[getting-started.md](getting-started.md).

## Starting the editor

```bash
ymer-editor                 # welcome screen
ymer-editor path/to/project # open a project (a directory, or its project.ymer)
ymer edit [path]            # the same, from the ymer tool
ymer                        # with no arguments: the same as `ymer edit`
```

The editor can be started on its own. With no project, or when the path is not
a project, it shows the **welcome screen**: "Ymer Editor", "No project is open.
Open a project to start.", and

- **Open project...** and a **path input** with an **Open** button (Enter in the
  input opens too). The input takes a project directory or a `project.ymer`
  path; quotes around it and a leading `~` are handled. There is no native
  folder picker (no such dependency in the workspace), so *Open project...*
  just moves the cursor to the path input.
- **New project...**: a form with a name and a folder. It creates
  `<folder>/<name>` like `ymer new` (the same name rules) and opens it.
- **Recent projects**: the last 10 opened, most recent first; click one to open
  it. The list is the text file `ymer/recent-projects.txt` in the config
  directory (`$XDG_CONFIG_HOME` or `~/.config` on Linux, `~/Library/Application
  Support` on macOS, `%APPDATA%` on Windows), one path per line. Projects that
  no longer exist are dropped when the list is read.
- A status line under the input shows why a project could not be opened, in
  plain words: `Not a Ymer project: <dir> (no project.ymer found)`, `Path does
  not exist: ...`, an unsupported `project.ymer` format, an unreadable file.

With a project open, the top bar's **Open...** and **Close** return to the
welcome screen. If the scene or a source file has unsaved changes, a
**Discard changes?** question with Save, Discard and Cancel comes first (Escape
cancels); the window's close button asks the same. The window title is
`<project> - Ymer Editor`, with `*` after the name while there are unsaved
changes.

Mouse and keyboard act exactly as the headless `EditorGui` API: click, drag
(a press that moves more than 4 pixels is a drag, applied on release), wheel,
typed text, Delete, Tab, Enter, Escape, arrows, Home/End and PageUp/PageDown
(source editor), Ctrl+S save, Ctrl+Z undo, Ctrl+Y or Ctrl+Shift+Z redo, Ctrl+B
build, Ctrl+D duplicate (and Ctrl+C/X/V/A in the source editor; on macOS the
Command key counts as Ctrl). Ctrl+= (or Ctrl++) and Ctrl+- zoom the UI by 0.25
per step, Ctrl+0 goes back to the screen's own scale (see [UI scale](#ui-scale)).
Resizing the window lays the editor out again.

Without a display (Linux with neither `DISPLAY` nor `WAYLAND_DISPLAY`) it exits
with status 1 and `error: no display: ...`. It never panics for that.

How a frame reaches the window: the editor draws with its own software renderer
(the one that writes the screenshots), and each frame's pixels are uploaded to a
wgpu texture and drawn over the window's surface as one fullscreen triangle.
Frames are only drawn when something changed, or about 60 times a second while
a game is playing. A frame is always rendered at the window's physical size
(at most 8192 x 8192; a larger window prints `error: the window is too large to
draw ...` once and keeps the last frame), and the presenter copies it texel for
texel (`textureLoad`, no sampling, so nothing is stretched or blurred); the
texture is recreated whenever the size changes. A minimised window (zero size)
is not drawn. When the surface is outdated (resize) or lost it is reconfigured
or recreated and the frame is shown, not dropped; a timeout asks for another
redraw.

### UI scale

The editor is laid out in **logical** pixels: logical size = physical window
size / UI scale. Every metric (panel sizes, fonts, borders, scrollbars), hit
test and the viewport use logical pixels, so the editor looks the same at any
scale and only gets sharper. The software renderer draws the logical draw list
at the scale: rectangles snap to whole physical pixels (thin lines keep at least
1 px), glyphs are rasterised at `font size * scale`, the scene is rendered at the
viewport's physical size and the selection frame is drawn on it in physical
pixels. `InputTranslator` takes physical pointer positions, wheel pixels and
window sizes and divides them by `EditorApp::scale()`; a wheel line (mouse
notch) is 40 logical pixels. Picking in the viewport uses the physical image
the user sees.

The code editor's monospace grid stays exact: `CodeGrid::for_scale` rounds the
column width (8 px at scale 1) and the line height (18 px) to whole physical
pixels, and the renderer draws the code font at the size whose advance is that
column width, advancing glyph by glyph in whole pixels.

Where the scale comes from, strongest first:

1. `ymer-editor --scale <factor|auto>` (also `--scale=1.5`).
2. The environment variable `YMER_UI_SCALE` (same values; also used by `ymer edit`).
3. The saved setting: `scale = auto` or a number in `settings.txt` next to
   `recent-projects.txt` in the config directory (`ymer/settings.txt`). Ctrl+=,
   Ctrl+- and Ctrl+0 write it.
4. `auto`: the window's `scale_factor()` (1.5, 2, 3 ... on a high-DPI screen),
   read at start and again on `ScaleFactorChanged` (moving the window to another
   monitor), which lays out and redraws at once.

Values are clamped to 0.5 to 4.0; something that is not a number is an error
(`error: invalid UI scale "abc": ...`, exit status 2 for `ymer-editor`). A
fixed scale ignores the screen's factor. A zoom step is 0.25 (from a scale that
is not on that grid, like 1.33, it snaps first: 1.33 -> 1.5); the new scale is
shown in the status bar (`UI scale 125%`) and saved as a fixed scale; Ctrl+0
saves `auto` again. Zoom works on the welcome screen too.

In the code, `ymer_editor::app::EditorApp` is the state machine
(`Welcome | Project(EditorGui)`, `open`, `request_close`, recents),
`app::input::InputTranslator` turns window events into calls on it, and
`window` holds the winit and wgpu glue. `cargo run -p ymer-editor --example
editor_shot -- <out dir>` also writes `editor_welcome.png`,
`editor_new_project.png` and `editor_confirm.png`, and `editor_scale1.png`,
`editor_scale15.png`, `editor_scale2.png` (the same project at scale 1, 1.5 and
2, at 1280x720, 1920x1080 and 2560x1440) with `_code` variants.

## Command line

```text
ymer new <name>   Create a new project in ./<name>
ymer init         Make the current directory a Ymer project
ymer edit [path]  Open the editor window (see above)
ymer export [--out <dir>] [--runner <path>] [--module <wasm>]
                  Build the game and write the release layout
                  (default out: ./export; --module skips the cargo build)
ymer              With no arguments: the same as `ymer edit`
ymer --help       Show this help
```

Run the commands from the project directory (`new` from its parent).
`ymer new` rejects names that contain `/` or `\`, and `.` and `..`.

## Export

`ymer export` (`ymer_editor::export`):

1. builds the module with `cargo build --release --target wasm32-unknown-unknown
   --message-format=json` in the module's crate directory (the project root, or
   the parent of `game.module`'s `build/`; it must contain a `Cargo.toml`) and
   copies the `.wasm` to `game.module`, unless `--module` points at an already
   built `.wasm`. The
   module is the `.wasm` that cargo reports in its `compiler-artifact` message
   for the project's package, so `CARGO_TARGET_DIR`, `build.target-dir` and
   workspaces work. `export::find_module` (the only `.wasm` in
   `<root>/target/wasm32-unknown-unknown/release`) is just a fallback for an
   already built module when cargo cannot be started;
2. writes `<out>/game.pak`: `game.ron` (from `project.ymer`, with the root
   `game.ron` as template when there is one), the
   module, and everything under the scenes, textures and prefabs directories.
   The output is deterministic: the same inputs give the same bytes;
3. copies the runner to `<out>/<name>` (`<name>.exe` on Windows). The name is the
   project name with characters other than letters, digits, `-`, `_`, `.` and
   space replaced by `_`. The runner is the `ymer-runner` binary next to the
   `ymer` executable unless `--runner` is given.

`project.ymer` is rejected when a directory path is the project root itself
(`.`), when the project name makes the executable name `.`, `..` or `game.pak`
(case-insensitive), and export fails with a clear error when `start_scene` is
not inside the scenes, textures or prefabs directory.

A release is therefore two files: the runner and `game.pak`. Updating the engine
of a released game means replacing the runner.

## GUI, first slice

`ymer_editor::gui` is the headless GUI layer the window is built on:

- `EditorState`: a pure state model for an open project (entity list read from the
  open scene, selection, inspector rows, a play/stop flag, a status line).
- `build_document`/`EditorGui`: the editor's `ymer-ui` document built from that state.
- `render_png`/`render_image`: a software renderer that draws the document to an
  image. `cargo run -p ymer-editor --example editor_shot -- <out dir> [project]`
  writes PNG files (default project: `examples/sandbox`).

Beyond that first slice the state also edits the scene (undo/redo, entity
operations, save, picking) and Play runs the game through `GameRuntime`.

### Project panel: scenes, UI files, images and mods

Under the hierarchy, **Project** lists what the game has (`gui/files.rs`): every
`.scene`, `.ui` and `.png` under the scenes, textures and prefabs directories, and
the mods in `mods/`. Files of a platform (`platform/3ds/`) are shown as `3ds: ...`.
*Refresh* and *Reload code* read the directories again.

- A scene opens for editing (`open_scene`); Save writes that file. It is refused
  while the open scene has unsaved changes. Play and Export still start in
  `start_scene`, with the open scene's edits in place of its file.
- A `.ui` file is drawn as in the game (`gui/preview.rs`): in the `game.ron` window,
  or on both 3DS screens for a file under `platform/3ds/`. The hierarchy lists its
  nodes and the inspector the node's fields, read-only; a click in the picture picks
  the topmost node. An image is shown enlarged, with its size.
- A scene's visible `Ui` screens are drawn in the scene view; selecting an entity
  with `Ui` shows that screen alone, also a hidden one. A screen without `source`
  is drawn by the module and shows only in Play.
- A scene under `platform/3ds/` uses the platform's own images.
- With nothing selected the inspector lists the loaded module's systems and components.

`cargo run -p ymer-editor --example project_tour -- <project> <out dir> [game.wasm]
[mod dir]...` clicks through all of it without a window and writes PNG files (its
Play arguments are Askr's).

Not done: editing `.ui` files, Play as a 3DS, folding in the file list.

### Code: the game module in the editor

Behaviour is not attached to an entity as a script. The game module (wasm)
declares components and systems; an entity gets behaviour by having the
components a system reads or writes (see [abi.md](abi.md)). The editor shows this:

- `EditorState::reload_module()` loads the module's `Description` without
  starting a game: the `with_module_override` file if set, else the project's
  module built with cargo (same `build_module` as Play and export, blocking).
  After a successful Build the editor loads the `.wasm` the build reported
  (`reload_module_from`) instead of running cargo a second time. Play, Reload
  code and Export first save the dirty source tabs (a failed save is shown in
  the status bar and stops the action), like Build does; Export, like Play, uses
  the edited scene, saved or not.
  It is never run by `open`, only by the "Reload code" button or an explicit
  call. `module_schema()` returns the `Description`, `module_error()` the last
  failure; failures also show in the status bar as `Code: ...` and never
  panic. A module whose component or field names contain anything but
  `A-Z`, `a-z`, `0-9` and `_` (for example a `.`) is rejected with an error
  naming the offender. The source file list (`src/**/*.rs`) does not follow
  symlinks. A failed reload clears the schema.
- `add_component(entity, name)` / `remove_component(entity, name)`: `Transform`
  and `Sprite` get their engine defaults, a module component the default from
  the schema. Both are undoable, mark the scene dirty and are refused while
  playing. `addable_components(entity)` lists what is missing. The inspector has
  an "Add component" dropdown and an `x` button on every component header.
- The inspector's "Code" section lists the systems that run on the selected
  entity (`systems_for_entity`: it has every component in the system's `reads`
  and `writes`, engine ones included; a system that names no component runs
  only on entities with at least one module component, as in the runtime) as `movement - reads Velocity, writes
  Position`, and, greyed out, systems that are exactly one component short
  (`lifetime - needs Lifetime`). A module component that no system names gets
  the hint "no system uses this component". Without a loaded schema the section
  says so.
- With the schema loaded, `set_field` checks module fields against their
  declared type: `u32` and `i32` must be whole numbers in range, `f32` finite
  and in range, `bool` `true` or `false`, arrays need the declared length.
  Without a schema the edit follows the shape of the current value.

### Code: mods with code

A project's mods (see [mods.md](mods.md), "Mods with code") are the folders
`<project>/mods/*/mod.json` and the `*.pak` files in `mods/`, read with
`ymer_mod::ModPack`. A mod without `module` in its `mod.json` is data only and is
left out. Mods are prebuilt: the editor reads the wasm from the mod and never
builds it.

- `reload_module()` also loads each mod's module `Description` (so does the
  stand-alone `reload_mods()`, which leaves the game module alone). `mod_schemas()`
  maps the mod id (from `mod.json`, in id order, the order mod systems run in) to
  the `Description` with the plain names the module declares, or to an error
  string. A mod that cannot be read (bad `mod.json`, corrupt `.pak`; keyed by its
  folder or file name), whose module is missing or fails to load, or whose
  component or field names are invalid (a `game:` prefix is allowed on a component
  name) never panics: `mod_errors()` gives `mod <id>: <error>` for each, they are
  appended to the status bar after a reload, and the Code section shows them
  (click one to see it whole in the status bar). The other mods still load, and
  mods load even when the game module fails. A repeated mod id keeps the first mod.
  Not checked in the editor: that a mod's `game:` components exist, are `public`
  and match the game's schema (the runtime disables such a mod).
- Names on an entity: a mod's own component `Name` is `<mod-id>/<Name>`
  (`dynamic: {"bob/Bob": {...}}` in the scene, saved and reloaded unchanged);
  `game:<Name>` in a mod system means the game's `<Name>`; engine components keep
  their names.
- The Code section lists the game's systems, then each mod's in mod-id order,
  with the same matching rule, prefixed with the mod id:
  `bob: bob - reads bob/Bob, game:Position, writes bob/Bob, game:Position` (the
  mod's own components shown as `<mod-id>/<Name>`, `game:` as the mod wrote it).
  Systems one component short are listed greyed out with the same prefix. A mod
  system's source is not in the project, so its line does not jump to a file;
  clicking it shows the full line in the status bar (the panel clips long lines).
  A system without components runs on entities with any module component, the
  game's or a mod's. With the game module not loaded the mods' systems still show.
- `addable_components()` lists the game's components, then the mods' as
  `<mod-id>/<Name>` (not their `game:` declarations). `add_component`,
  `remove_component`, `set_field` and `component_is_unused` work for them with the
  mod's schema (defaults, field types and ranges as for the game); an unknown mod,
  an unknown component or a mod that failed to load is an error and changes
  nothing. Undo, redo and save work as for any module component.
- The inspector tags a mod component `mod <mod-id>`; the game's use `module`,
  engine components `engine`.
- Play loads the project's `mods/` the way `ymer-runner` loads `mods/` next to
  itself (see [Play](#play-runs-the-game-like-the-runner)).
- Not done: a mod's `game:` references are not checked against the game's schema.

### Play runs the game like the runner

Play exports the game (with the edited scene, saved or not) into a temporary
`game.pak` and loads it the way `ymer-runner` does:

- `game.ron` is `Project::export_manifest()`, so the root `game.ron` template's
  presentation fields apply (texture filter, clear colour, UI font, net).
- The project's `mods/` (folders with `mod.json` and `.pak` files) are layered
  over the game's files with `runner::apply_mods_packs` (protected paths as in
  the runner) and their modules load with `GameRuntime::load_with_mods`, so
  `asset_read`, `asset_list` and `texture_id` see the same files as in the
  exported game. Saves and mod choices stay in memory: Play never writes into
  the project.
- Keys reach the game: the window sends every physical key down and up as
  `InputEvent::GameKey` with the web `KeyboardEvent.code` name (`KeyD`,
  `ArrowLeft`; `window::game_key_code`), the same names the runner uses, and
  `EditorState::game_key` puts it in the game's `Input`. After each step the
  editor ends the input frame (`Input::end_frame`), so a press is reported for
  one frame, as in the runner. The editor's own key handling still runs (a
  shortcut such as Ctrl+S still saves).
- While playing, the viewport looks through the game's active camera when the
  world has one (`ViewMode::GameCamera`), so a camera that follows the player
  looks as in the game; without a camera it keeps the editor's fitted view.
- The viewport draws what the runner's window (and `GameRuntime::render_image`)
  draws: `game.ron`'s clear colour and texture filter, the world, then the
  module's UI (`ymer_ui`) on top in the game's UI font (`viewport::render_frame`,
  every texture in the game loaded as `render_image` does). The UI is laid out
  in game points with the game's `game.ron` window fitted to the viewport: the
  scale is `min(viewport width / window width, viewport height / window
  height)`, so a 960 x 540 game's UI looks as in its window, only smaller or
  larger. The game's `Screen` is the viewport in pixels, so `ymer_ui` gets that
  scale as in the runner. The "Playing" tag sits in the viewport's bottom left
  corner, off the game's UI.
- UI input goes the runner's way (`gui/play.rs`): before each step the editor
  runs the UI frame (`doc_host::run_ui_frame_with_input` with
  `ui_input_from_core`), so hover, `DocumentFocus` and clicks on buttons reach
  the module in the same step. The pointer over the viewport is the game's
  mouse position in viewport pixels (`EditorGui::game_pointer`; off the
  viewport it is off the game's window); a left press over the viewport reaches
  the game, and so does the release of a press it got (`game_button`). Typed
  text reaches the game's `Input` too (its UI's text fields).
- While the editor takes the keyboard (a question is open, a field has the
  focus, or Code mode's source editor gets the keys;
  `EditorGui::keyboard_captured`) key presses and text do not reach the game;
  releases always do. When the window loses the focus
  (`InputEvent::FocusLost`) the game lets go of every key and the mouse button
  the editor pressed in it (`EditorState::release_game_input`).
- Live view (E-29, `gui/live.rs`): while playing, the hierarchy becomes
  **Running world**, the entities of the running world rather than the scene
  (a module that spawns its rooms, tiles and monsters shows them all). Rows are
  sorted by the entity's index in the world (bevy's, `#<id>` under the label;
  not the id the module sees, which is handed out on first use), labelled with
  `Name` or `Entity <id>`, with a short component summary. A search box (part
  of the label or the id) and a component filter (part of a component name,
  any case) narrow the list; the count line says how many match of how many
  there are. The list shows pages of `LIVE_PAGE` (100) rows in a scrolling
  panel, with `<` and `>` when there are more, so 3,000 entities stay cheap to
  rebuild every frame (only the shown rows get their component summary unless
  the component filter needs it). Resources are not listed.
- A click on a row, or on a sprite in the viewport, selects that running
  entity (`EditorState::select_live`, `pick_live_at`). Picking goes through
  the game's camera as the viewport draws it (the active camera's
  view-projection, unprojected to the plane z = 0; the editor's fitted view
  without a camera); the nearest sprite (largest z) wins and a click on
  nothing clears the selection. Paused, every click in the viewport picks and
  none reaches the game; running, a click on the game's own UI is the game's
  and does not pick. Selecting a scene entity while playing (or having one
  selected when Play starts) selects its running entity when the two were
  matched at load. The selected sprite gets the selection frame.
- The inspector shows the selected entity's engine and module components with
  their current values, read-only (no edit widgets), read again every frame;
  only that entity is read. When it despawns the title says
  `<label> (despawned)` and the rows go. The Code section appears when the
  entity came from the scene.
- **Pause** / **Resume** and **Step** sit in the top bar while playing.
  Paused, `step` (the window's tick) does nothing but the view still draws;
  Step (`step_once`) advances exactly one frame (1/60 s) and keeps the game
  paused. Keys held stay held over steps; a press lasts the frame it is
  stepped in. Pausing lets go of a mouse button the game held. The viewport's
  tag and the status bar say "Paused". Play again starts unpaused.
- Not done (E-29): the list does not scroll to a selection picked in the
  view; the module's entity ids are not shown; the component filter is
  free text, not a list of the components present; values are text, not
  folded trees.
- Not done: other mouse buttons and the wheel do not reach the game; a game UI
  text field gets typed text, but a held editing key (Backspace) does not
  repeat in it as in the runner. The world and the UI are drawn into a new
  software renderer each frame (textures and the font atlas loaded again), as
  the viewport did before.

### Code mode: editing the module's Rust source

The top bar has a **Scene | Code** switch. Code mode replaces the hierarchy and
the viewport with the module crate's source: a file list (`src/**/*.rs` of the
module's crate directory, see `Project::module_crate_dir`) on the left, tabs and a text editor with line numbers in the
middle, and a **Problems** panel at the bottom. The inspector stays, so its Code
section still works.

- Model (pure, no window): `CodeEditor` holds the file list, the open tabs and an
  internal clipboard string; `SourceFile` is one buffer with cursor, selection,
  insert/newline/backspace/delete/Tab (4 spaces, a multi-line selection indents;
  Shift+Tab dedents), arrows, Home (first non-blank, then column 0), End,
  PageUp/PageDown, word and document moves, and its own undo/redo (separate from
  the scene's; a run of typed characters is one step). A file is dirty when its
  undo depth differs from the saved one. Newline keeps the indentation and adds a
  level after `{`. Only `.rs` files under `src/` can be opened.
- Keys (headless API on `EditorGui`): `type_text`, `press_key`, `press_code_key(key,
  shift, ctrl)`, `code_move(Move, extend)`, `scroll_code`. A click in the text
  places the cursor, a drag selects. Shortcuts in Code mode: Ctrl+Z/Y undo/redo the
  text, Ctrl+C/X/V/A, Ctrl+S saves the dirty source files and then the scene,
  Ctrl+B builds.
- Syntax colouring: `highlight(line)` / `highlight_with(line, &mut LexState)` is a
  small pure lexer returning gap-free char ranges with a `TokenKind` (keyword,
  string, comment, number, type, function, macro, lifetime, attribute). Block
  comments and strings carry over lines through `LexState`.
- The text view is a clipped stack of absolutely placed `ymer-ui` nodes (one label
  per token, selection bands, caret) on a fixed grid: 8 px columns, 18 px lines
  (`CHAR_W`, `LINE_H`). Text of exactly `CODE_FONT_SIZE` is drawn in the bundled
  DejaVu Sans Mono by the software renderer (`MONO_FONT`); the font size is a line
  height in `ab_glyph`, which is why it is 15.47 and not 13.3. A windowed frontend
  must do the same mapping. At other UI scales the grid is `CodeGrid` (whole
  physical pixels, see [UI scale](#ui-scale)).
- Build: the **Build** button / Ctrl+B saves the dirty files, then calls the
  `BuildRunner` (`EditorGui::with_runner`; the default `CargoRunner` runs `cargo
  build --release --target wasm32-unknown-unknown --message-format=json` in the
  module's crate directory, blocking, and copies the `.wasm` to `game.module`;
  `CargoRunner::with_command` replaces cargo in tests). `parse_cargo_json` turns the compiler messages
  into `Diagnostic { level, message, file, line, column }` (one-based; `file`
  relative to the crate; the summary lines "aborting due to..." are dropped).
  They fill the Problems panel and mark lines in the gutter; clicking a problem
  opens the file with the cursor there. A successful build calls
  `reload_module()` so the Code section and the schema update; a failed one keeps
  the old schema. Builds are refused while the game plays.
- Jump from systems: a system line in the inspector's Code section is a button.
  `jump_to_system(name)` finds `.system(<id>, "name", ...)` (the string may be on a
  later line) and puts the cursor on the name; if there is no registration it
  falls back to `fn name`.
- Scaffolding: **New component** and **New system** insert, below the cursor line
  (or on it if it is blank), indented like the code above it, the guest API's
  declarations and select the new name: `m.component("NewComponent", &[("value",
  FieldType::F32)], r#"{"value":0.0}"#);` and `m.system(<next free id>,
  "new_system", &[], &[], |_dt, rows| { ... });`. Names get a number suffix when
  taken; the id is one more than the highest used in the source and the schema.
  The templates assume `FieldType` is imported, as in the sandbox.

## Planned

- Live feedback while dragging in the window (a drag is applied when the button
  is released), a native folder picker for *Open project...*, a high-DPI scale
  factor, and the remaining panels of the Ymer 1 editor. The Ymer 2.0 plan
  describes these.
- Importing glTF models as prefabs.
