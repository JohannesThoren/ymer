# Building and testing

## Build the engine

```bash
cargo build --workspace
```

Dependencies are built optimised even in debug builds
(`[profile.dev.package."*"]`); otherwise naga, wgpu and wasmtime are painfully
slow. A clean build of the whole workspace takes a couple of minutes the first
time. `target/` can grow to many gigabytes with wgpu and wasmtime, so
`cargo clean -p <crate>` is a gentler way to free space than a full clean.

The two binaries you usually want:

```bash
cargo build -p ymer-editor    # target/debug/ymer       (CLI)
cargo build -p ymer-runtime   # target/debug/ymer-runner (runner)
```

On Linux, winit needs X11 headers to build: `libx11-dev libxkbcommon-dev`.

## Build a game module

A module is a cargo package with `crate-type = ["cdylib"]`, built for
`wasm32-unknown-unknown`:

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown --manifest-path examples/sandbox/Cargo.toml
```

`examples/sandbox` is its own package with an empty `[workspace]` table, so it is
not a member of the engine workspace and has its own `Cargo.lock` and `target/`.
Its output is `examples/sandbox/target/wasm32-unknown-unknown/release/sandbox.wasm`.
For your own game, use `ymer export` ([editor.md](editor.md)), which runs the same
build.

## Run a game

```bash
cargo run -p ymer-runtime --bin ymer-runner -- <game.pak or directory with game.ron>
```

Without an argument, the runner uses `game.pak` next to its own executable.
Mods in `mods/` next to the executable are layered over the game (`--no-mods` skips
them, see [mods.md](mods.md)). A game's persistent data (`storage_*` imports) goes to
`saves/<game name>/` next to the executable. The runner needs a display; without one
(`DISPLAY` and `WAYLAND_DISPLAY` unset on Linux) it loads the game, logs its name and
exits with a window error. Everything before the window is covered by
`ymer-runtime/tests/runner_smoke.rs`.

## Render without a window

Rendering does not need a window. These examples render to an offscreen texture;
`headless` and `scene_roundtrip` need the `demo` feature:

```bash
cargo run -p ymer-runtime --features demo --example headless
cargo run -p ymer-runtime --features demo --example scene_roundtrip
cargo run -p ymer-runtime --example sprites2d
cargo run -p ymer-runtime --example physics
```

`scene_roundtrip` is also a regression test: it builds a scene, saves it, loads it
into an empty world, animates both the same amount and compares the pixels byte
for byte.

On a Linux server without a GPU, use Mesa's software Vulkan:

```bash
apt-get install mesa-vulkan-drivers vulkan-tools libvulkan1
cargo run -p ymer-runtime --features demo --example headless
```

(CI does the same with lavapipe and lets the Vulkan loader find the driver
itself.)

## Tests

Run the tests of the crate you are working on:

```bash
cargo test -p ymer-scene
cargo test -p ymer-editor --test export
cargo test -p ymer-runtime --test game_runtime
cargo test -p ymer-runtime --test game_storage
cargo test -p ymer-script --test sandbox_e2e   # builds examples/sandbox for wasm32
```

The whole suite is `cargo test --workspace --features ymer-runtime/demo`. It is
slow and large on disk, so prefer per-crate runs while developing.

Notable tests:

- `ymer-scene/tests/dynamic.rs`: module component types, the `dynamic:` key.
- `ymer-editor/tests/project.rs` and `export.rs`: `project.ymer`, the CLI, a
  deterministic `game.pak`.
- `ymer-editor/tests/askr_project.rs`: a project laid out like Askr (module crate in
  `module/`, `game.ron` template, marker components, entity fields). Its `#[ignore]`d
  test opens the Askr checkout (`YMER_ASKR_DIR`, default `../askr`), builds it,
  plays it and walks right; `YMER_EDITOR_SHOTS=<dir>` writes screenshots.
- `ymer-runtime/tests/game_runtime.rs`: loading a game and stepping module systems.
- `ymer-runtime/tests/game_storage.rs`: storage imports end to end (WAT module), key
  sanitising, limits and persistence across two runtimes.
- `ymer-runtime/tests/game_scene_io.rs`: `save_scene` / `load_scene` round trips,
  including dynamic components, engine components and parent links.
- `ymer-runtime/tests/runner_smoke.rs`: the runner path without a window (game directory,
  mod shadowing a scene, 120 frames) and the `ymer-runner` binary's help and error paths.
- `ymer-script/tests/sandbox_e2e.rs`: builds the sandbox module for real wasm32 and
  runs it through the host loader.

## Web and other targets

`ymer-runtime` has a `wasm32-unknown-unknown` configuration that leaves out the
module loader (wasmtime does not run in a browser); CI only checks that it
compiles. Running game modules on the web, and on 3DS, is planned and not
implemented. `3ds/` is a separate cargo workspace for the 3DS backend and needs
devkitPro; see `3ds/README.md`.
