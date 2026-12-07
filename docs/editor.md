# Editor

**Status:** a windowed GUI editor is planned and not written. `ymer-editor`
today is four things: the `project.ymer` file (`Project`), the `ymer` command
line tool, export, and a first slice of the GUI (see below). The Ymer 1 editor,
with its panels, gizmos and play mode, is gone from this branch; it remains on
the `ymer-1` branch.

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
  that name, and `game.ron` points to it.
- `Project` API: `create(root, name)` (the directory must not exist or be empty),
  `init(root)` (adds only `project.ymer` to an existing directory, never
  overwrites), `open(root)`, `save()`, and `game_manifest()` (the `GameManifest`
  that export writes as `game.ron`).

`ymer new` also creates the three directories and an empty `scenes/main.scene`.
It does not create a `Cargo.toml` or any module code; see
[getting-started.md](getting-started.md).

## Command line

```text
ymer new <name>   Create a new project in ./<name>
ymer init         Make the current directory a Ymer project
ymer export [--out <dir>] [--runner <path>] [--module <wasm>]
                  Build the game and write the release layout
                  (default out: ./export; --module skips the cargo build)
ymer --help       Show this help
```

Run the commands from the project directory (`new` from its parent).
`ymer new` rejects names that contain `/` or `\`, and `.` and `..`.

## Export

`ymer export` (`ymer_editor::export`):

1. builds the module with `cargo build --release --target wasm32-unknown-unknown`
   in the project root (the root must contain a `Cargo.toml`), unless `--module`
   points at an already built `.wasm`;
2. writes `<out>/game.pak`: `game.ron` (generated from `project.ymer`), the
   module, and everything under the scenes, textures and prefabs directories.
   The output is deterministic: the same inputs give the same bytes;
3. copies the runner to `<out>/<name>` (`<name>.exe` on Windows). The name is the
   project name with characters other than letters, digits, `-`, `_`, `.` and
   space replaced by `_`. The runner is the `ymer-runner` binary next to the
   `ymer` executable unless `--runner` is given.

A release is therefore two files: the runner and `game.pak`. Updating the engine
of a released game means replacing the runner.

## GUI, first slice

`ymer_editor::gui` has, so far, no window:

- `EditorState`: a pure state model for an open project (entity list read from the
  start scene, selection, inspector rows, a play/stop flag, a status line).
- `build_document`/`EditorGui`: the editor's `ymer-ui` document built from that state.
- `render_png`/`render_image`: a software renderer that draws the document to an
  image. `cargo run -p ymer-editor --example editor_shot -- <out dir> [project]`
  writes PNG files (default project: `examples/sandbox`).

Beyond that first slice the state also edits the scene (undo/redo, entity
operations, save, picking) and Play runs the game through `GameRuntime`.

### Code: the game module in the editor

Behaviour is not attached to an entity as a script. The game module (wasm)
declares components and systems; an entity gets behaviour by having the
components a system reads or writes (see [abi.md](abi.md)). The editor shows this:

- `EditorState::reload_module()` loads the module's `Description` without
  starting a game: the `with_module_override` file if set, else the project's
  module built with cargo (same `build_module` as Play and export, blocking).
  It is never run by `open`, only by the "Reload code" button or an explicit
  call. `module_schema()` returns the `Description`, `module_error()` the last
  failure; failures also show in the status bar as `Code: ...` and never
  panic. A failed reload clears the schema.
- `add_component(entity, name)` / `remove_component(entity, name)`: `Transform`
  and `Sprite` get their engine defaults, a module component the default from
  the schema. Both are undoable, mark the scene dirty and are refused while
  playing. `addable_components(entity)` lists what is missing. The inspector has
  an "Add component" dropdown and an `x` button on every component header.
- The inspector's "Code" section lists the systems that run on the selected
  entity (`systems_for_entity`: it has every component in the system's `reads`
  and `writes`, engine ones included) as `movement - reads Velocity, writes
  Position`, and, greyed out, systems that are exactly one component short
  (`lifetime - needs Lifetime`). A module component that no system names gets
  the hint "no system uses this component". Without a loaded schema the section
  says so.
- With the schema loaded, `set_field` checks module fields against their
  declared type: `u32` and `i32` must be whole numbers in range, `f32` finite
  and in range, `bool` `true` or `false`, arrays need the declared length.
  Without a schema the edit follows the shape of the current value.

## Planned

- The windowed editor (built on `ymer-ui` and `GameRuntime`, in English): show all
  entities including the module's components, edit scenes, Play through
  `GameRuntime`, rebuild the module, export from the GUI. The Ymer 2.0 plan
  describes this.
- Importing glTF models as prefabs.
