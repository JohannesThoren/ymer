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

The play flag is state only; Play through `GameRuntime` is not connected.

## Planned

- The windowed editor (built on `ymer-ui` and `GameRuntime`, in English): show all
  entities including the module's components, edit scenes, Play through
  `GameRuntime`, rebuild the module, export from the GUI. The Ymer 2.0 plan
  describes this.
- Importing glTF models as prefabs.
