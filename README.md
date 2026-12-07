# Ymer

Ymer is a game engine written in Rust. Version 2.0 is a rebuild around one idea:
a single runtime loads any Ymer game, and a game is a Rust module compiled to
`wasm32` plus data (scenes, textures, models).

This branch (`ymer-2`) is a work in progress. Everything described as
"planned" below does not exist yet.

## How it fits together

- **The runtime owns the engine.** It owns the ECS world and its entities, the
  built-in components (`Transform`, `Camera`, `MeshInstance`, `Sprite`, ...),
  rendering (wgpu), input, time, physics, and scene loading and saving.
- **The game is a module.** Game rules, the game's own component types and its
  systems live in a Rust crate built as a `cdylib` for `wasm32-unknown-unknown`.
  The module declares its components and systems at load time; each frame the
  runtime passes the matching entities to the module's systems as a binary
  rows blob and applies the changed values and spawn/despawn commands that come
  back. The module never touches the world directly. The contract is in
  [`docs/abi.md`](docs/abi.md) (ABI v1, still a draft).
- **The runtime does not know about projects.** It reads a game manifest,
  `game.ron`, and an asset source (a directory of loose files or a `game.pak`
  archive).
- **The editor works on projects.** A project is a directory with a
  `project.ymer` file in its root, which Ymer generates (`ymer new`,
  `ymer init`); nobody writes it by hand. The runtime never reads it.
  `ymer export` turns a project into a release: a runner executable named after
  the project, next to a `game.pak` that holds `game.ron`, the module, scenes,
  textures and prefabs. `project.ymer` is not included.
- **Mods are data packs** (planned for loading in 2.0, see below). A mod changes
  data, scenes and assets, not the game module.

## Status

Implemented:

- `GameRuntime`: loads `game.ron`, the wasm module, builds the type registry and
  spawns the start scene; steps the module's systems headless or inside a window.
- `ymer-runner`: a native window that runs a game from a `game.pak` or from a
  directory containing `game.ron`.
- Module ABI v1 and the `guest` helper feature in `ymer-core`.
- Scene files (RON) with built-in and module-defined (`dynamic:`) components.
- The `ymer` command line tool: `new`, `init`, `export`.
- `.pak` archives and `ModPack` data packs as libraries.
- A reference module, `examples/sandbox`.

Planned (not implemented):

- A windowed GUI editor. `ymer-editor` today is the project file, the CLI,
  export, and a first slice of the GUI (`ymer_editor::gui`: editor state, a
  `ymer-ui` document and a software renderer that writes PNG files; no window).
- UI across the module boundary (a module handing a UI tree to the runtime).
- Running modules on the web or on 3DS; only desktop (wasmtime) runs modules.
- Loading mods in the runner; the `ModPack` library exists, but the runner
  does not load mod packs yet.
- Host imports for storage, network, mod files and UI. The imports that exist
  (log, time, random, input) are specified in [`docs/abi.md`](docs/abi.md).

## Crates

| Crate | What it is |
|---|---|
| `ymer-core` | Shared basic types: time, math, transforms, camera, input, physics. Feature `guest` is the helper code for writing a game module (without bevy_ecs). |
| `ymer-scene` | Type registry and scene format; also component types registered at runtime from a module's description. |
| `ymer-script` | Loads and runs game modules (wasm32) with wasmtime; host side of ABI v1. |
| `ymer-runtime` | Owns the window, ECS world, renderer and game loop. Contains `GameRuntime` and the `ymer-runner` binary. |
| `ymer-editor` | The `ymer` binary: `Project` (`project.ymer`), the CLI, export, and the first slice of the GUI editor. |
| `ymer-render` | The wgpu GPU layer. Does not know about ECS; it is fed a `RenderList`. Also glTF import. |
| `ymer-gfx` | The renderer's vocabulary (vertices, meshes, `RenderList`, the `Backend` trait), with no renderer in it. |
| `ymer-render-soft` | A software renderer for `RenderList`; no GPU. |
| `ymer-pica` | PICA200 (Nintendo 3DS) data conversions: texture tiling, matrix order, index narrowing. No libctru. |
| `ymer-ui` | Retained-mode UI as data. Standalone; depends on no other Ymer crate. |
| `ymer-pak` | The `.pak` archive format. |
| `ymer-mod` | Mods as data packs (directory or `.pak`) with a content digest. Builds for wasm32. |
| `ymer-net` | WebSocket client and HTTP client. Nothing game specific. |

`examples/sandbox` is a separate cargo package (not a workspace member): the
reference game module. `3ds/` is a separate workspace for the 3DS backend; it
is not part of the 2.0 module work.

## Build, run, test

Requirements: a recent Rust toolchain (edition 2024) and, to build game modules,
the wasm target: `rustup target add wasm32-unknown-unknown`. On Linux, winit
needs X11 headers (`libx11-dev libxkbcommon-dev`).

```bash
# Build the engine, the CLI and the runner
cargo build -p ymer-editor -p ymer-runtime

# CLI
cargo run -p ymer-editor --bin ymer -- --help
cargo run -p ymer-editor --bin ymer -- new my-game

# Runner (a .pak, or a directory containing game.ron)
cargo run -p ymer-runtime --bin ymer-runner -- path/to/game.pak

# Build the reference module for wasm32
cargo build --release --target wasm32-unknown-unknown --manifest-path examples/sandbox/Cargo.toml

# Tests for one crate
cargo test -p ymer-scene
```

See [`docs/getting-started.md`](docs/getting-started.md) for a full walk-through
and [`docs/building.md`](docs/building.md) for details.

## Documentation

Start at [`docs/README.md`](docs/README.md). The 2.0 design decisions are in
[`docs/ymer-2-plan.md`](docs/ymer-2-plan.md) (in Swedish).

## Platforms

- Desktop: the runtime and runner, on top of wgpu and winit. CI runs on Linux
  only; other desktop platforms are untested.
- Web: `ymer-runtime` has a `wasm32-unknown-unknown` configuration without the
  module loader (wasmtime does not run in the browser). Running game modules on
  the web is planned, not implemented.
- Nintendo 3DS: backend data conversions and a separate workspace exist
  (`ymer-pica`, `3ds/`); module support on 3DS is planned, not implemented.

## Licence

LGJT License v1 – see [LICENSE](LICENSE).

In short: you may download, read and run the code privately and
non-commercially. Everything else (commercial use, hosting, building on the
code, reusing parts in other projects) requires prior written permission.
A public repository does not by itself grant any right to use it.

Dependencies have their own licences, see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
