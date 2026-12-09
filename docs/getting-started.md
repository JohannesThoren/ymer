# Getting started

This walks through making a game: create a project, write a module, build it,
run it and export it. The steps below use the `ymer` command line tool and a
text editor; the windowed editor (see [Start the editor](#start-the-editor)) can
open and edit the same project.

## Requirements

- A recent Rust toolchain (the workspace uses edition 2024).
- The wasm target for game modules: `rustup target add wasm32-unknown-unknown`.
- A GPU with Vulkan, Metal, DX12 or GL to open the runner window. On Linux, winit
  needs `libx11-dev libxkbcommon-dev` to build.

Build the tools once, from the engine checkout (referred to as `$YMER` below):

```bash
cd $YMER
cargo build -p ymer-editor -p ymer-runtime
```

This produces `target/debug/ymer` (the CLI), `target/debug/ymer-editor` (the
editor window) and `target/debug/ymer-runner` (the runner), next to each other. `ymer export` looks for `ymer-runner` next to its
own executable, so keep them together or pass `--runner`.

## Start the editor

```bash
$YMER/target/debug/ymer-editor              # welcome screen
$YMER/target/debug/ymer-editor ~/games/my-game
$YMER/target/debug/ymer edit ~/games/my-game   # the same
```

Started without a project (or with a path that is not one), the editor shows a
welcome screen that says "No project is open. Open a project to start." There
you type or paste a project folder (or its `project.ymer`) and press Open, pick
one under *Recent projects*, or choose *New project...* to create one (a name
and a folder). Inside a project the top bar's *Open...* and *Close* come back to
this screen. The editor needs a display; without one it exits with
`error: no display`. [editor.md](editor.md#starting-the-editor) has the details.

## 1. Create a project

```bash
cd ~/games
$YMER/target/debug/ymer new my-game
```

This creates `my-game/` with `project.ymer`, empty `scenes/`, `textures/` and
`prefabs/` directories, and an empty `scenes/main.scene`. `ymer init` does the
same for an existing directory: it only adds `project.ymer` and refuses to
overwrite one. See [editor.md](editor.md) for the file.

## 2. Write a module

The module is an ordinary cargo package in the project root. It must be a
`cdylib` and depend on `ymer-core` with only the `guest` feature (this keeps
bevy_ecs out of the module):

```toml
# my-game/Cargo.toml
[package]
name = "my-game"
version = "0.1.0"
edition = "2024"

# Needed if the project sits inside another cargo workspace.
[workspace]

[lib]
crate-type = ["cdylib"]

[dependencies]
ymer-core = { path = "/path/to/ymer/crates/ymer-core", default-features = false, features = ["guest"] }

[profile.release]
opt-level = "s"
lto = true
panic = "abort"
```

```rust
// my-game/src/lib.rs
use ymer_core::guest::{FieldType, ModuleBuilder};

ymer_core::declare_module!(init);

fn init(m: &mut ModuleBuilder) {
    m.component("Position", &[("pos", FieldType::F32s(3))], r#"{"pos":[0.0,0.0,0.0]}"#);
    m.component("Velocity", &[("vel", FieldType::F32s(3))], r#"{"vel":[0.0,0.0,0.0]}"#);

    // System 0 reads Velocity and writes Position. Entities that have
    // both components are passed to it.
    m.system(0, "movement", &["Velocity"], &["Position"], |dt, rows| {
        let vel = rows.field("Velocity", "vel");
        let pos = rows.field("Position", "pos");
        for r in 0..rows.len() {
            let v = rows.get_f32s::<3>(r, vel);
            let mut p = rows.get_f32s::<3>(r, pos);
            for i in 0..3 {
                p[i] += v[i] * dt;
            }
            rows.set_f32s(r, pos, p);
        }
    });
}
```

This is the same shape as `examples/sandbox/src/lib.rs`, which also shows a system
that despawns entities (`rows.despawn(rows.entity(r))`). The helpers:

- `ModuleBuilder::component(name, fields, default_json)` declares a component.
  Field types: `F32`, `I32`, `U32`, `Bool`, `F32s(n)`, `I32s(n)`, `U32s(n)` with
  `n` from 1 to 16. `default_json` is a JSON object with every field.
- `ModuleBuilder::system(id, name, reads, writes, closure)` declares a system. The
  closure gets `dt` and a `Rows` view. Only components named in `writes` are
  applied back to the world. System ids must be unique; systems run in id order.
- `Rows`: `len()`, `entity(row)`, `field(component, field)` (look up once, before
  the loop), `get_*`/`set_*` for each field type, `despawn(entity)`,
  `spawn(&[(component, &[(field, Value)])])`.
- `ymer_core::guest::log(LogLevel::Info, "text")` writes to the runtime's log and
  debug console.
- `ymer_core::declare_module!(init)` generates the exports the runtime requires.

Components that a system does not list in `reads` or `writes` are not visible to
it. Time, random numbers and input are host imports (for example
`ymer_core::guest::key_down`, `time_seconds`, `random_u32`); [abi.md](abi.md)
lists what exists.

## 3. Write a scene

Scene files are RON ([scene-format.md](scene-format.md)). Replace
`scenes/main.scene` with something the runner can show: a camera, a cube, and an
entity with your module's components.

```ron
Scene(
  entities: [
    SceneEntity(
      id: 1,
      components: {
        "Name": ("Camera"),
        "Transform": (translation:(0.0,0.0,6.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0)),
        "Camera": (fov_y_radians:1.0471976,z_near:0.1,z_far:1000.0),
      },
    ),
    SceneEntity(
      id: 2,
      components: {
        "Name": ("Cube"),
        "Transform": (translation:(0.0,0.0,0.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0)),
        "MeshInstance": (mesh:"builtin/cube",texture:"",color:(r:0.8,g:0.8,b:0.9,a:1.0)),
      },
      dynamic: {
        "Position": {"pos":[0.0,0.0,0.0]},
        "Velocity": {"vel":[1.0,0.0,0.0]},
      },
    ),
  ],
)
```

Note that the module's `Position` is its own data; it does not move the cube's
`Transform`. A module changes only its own components (and spawns or despawns
entities), so tying game state to what is drawn is not possible yet.
Treat this as the shape of a game rather than a finished one.

## 4. Build

`ymer export` builds the module for you (see below), but you can also do it by
hand:

```bash
cd my-game
cargo build --release --target wasm32-unknown-unknown
# -> target/wasm32-unknown-unknown/release/my_game.wasm
```

## 5. Export and run

```bash
$YMER/target/debug/ymer export          # writes ./export/
ls export                               # my-game  game.pak
./export/my-game                        # the runner, which reads game.pak next to itself
```

`ymer export` runs `cargo build --release --target wasm32-unknown-unknown` in the
project root, expects exactly one `.wasm` in `target/wasm32-unknown-unknown/release/`,
packs `game.ron`, the module and the contents of `scenes/`, `textures/` and
`prefabs/` into `game.pak`, and copies the runner to `export/<name>`.

Options: `--out <dir>` (default `./export`), `--runner <path>`, `--module <wasm>`
(use an already built module and skip the cargo build).

You can also run the runner on a pak directly, from the engine checkout:

```bash
cargo run -p ymer-runtime --bin ymer-runner -- ~/games/my-game/export/game.pak
```

`ymer-runner [PATH]`: `PATH` is a `.pak` or a directory containing `game.ron`;
without it, `game.pak` next to the executable is used. A project directory is not
a game directory: it has `project.ymer`, not `game.ron`. To run a project
directly, open it in the editor and press Play.

If the module misbehaves (a trap, running out of fuel, bad output), the runner logs
the error once and stops stepping the module; the window stays open.

## Common problems

**`no runner found next to the ymer executable`**: build `ymer-runtime` as well
(`cargo build -p ymer-runtime`) or pass `--runner`.

**`building the game module failed`**: check that the wasm target is installed
and that the module's crate has a `Cargo.toml` with `crate-type = ["cdylib"]`.
The crate is the project root, or, when `game.module` is `<dir>/build/<name>.wasm`,
`<dir>` (see [editor.md](editor.md#projectymer)).

**`found more than one .wasm module`**: remove stale `.wasm` files from
`target/wasm32-unknown-unknown/release/` (not `deps/`).

**`scene uses dynamic component '...' that no module has registered`**: the scene
names a component that the module does not declare.
