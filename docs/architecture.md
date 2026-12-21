# Architecture

## The split

- The **runtime** (`ymer-runtime`) owns everything engine specific: the ECS
  world and entities, built-in components, rendering, input, time, physics,
  scene loading and saving.
- The **game module** owns everything game specific: rules, the game's own
  component types, systems and data. It is Rust compiled to
  `wasm32-unknown-unknown` and is the only kind of game code Ymer 2.0 runs.
  Nothing is compiled into the runtime, and a game does not link the editor.
- The **editor** (`ymer-editor`) works on projects. The runtime knows nothing
  about projects; it reads a game manifest.

## Crates

| Crate | Responsibility | Notable dependencies |
|---|---|---|
| `ymer-core` | Time, math, `Transform`, `Camera`, `Input`, hierarchy propagation, physics. Feature `engine` (default) is all of that; feature `guest` is the module helper code. | bevy_ecs, glam (only with `engine`) |
| `ymer-scene` | Type registry, RON scenes, dynamic (module) component types | ymer-core, ron, serde_json |
| `ymer-script` | Loads and runs game modules with wasmtime or wasmi; host side of the ABI; recording and replay (`trace`) | wasmtime and/or wasmi (features) |
| `ymer-game` | `GameRuntime` without window, GPU or native network: ECS world, scene loading, module ABI, systems, the module's UI tree, `build_render_list`, `render_image`, storage, mods, `NetHub`. Builds for the desktop and for the 3DS. Features `wasmtime`, `wasmi`, `native-net` (otherwise `UnsupportedNet`), `native-zstd` | ymer-script, ymer-scene, ymer-ui, ymer-mod, ymer-pak, ymer-gfx, ymer-render-soft |
| `ymer-runtime` | Window, game loop, the `ymer-runner` binary; re-exports `ymer-game`'s modules under its old paths (`ymer_runtime::game_runtime::GameRuntime` ...) | ymer-game (all desktop features), ymer-render, winit |
| `ymer-editor` | `Project`, the `ymer` CLI, export | ymer-runtime (only the `GameManifest` type), ymer-scene, ymer-pak |
| `ymer-render` | wgpu device, render targets, meshes, textures, pipelines, glTF import | wgpu, winit |
| `ymer-gfx` | Renderer vocabulary: vertices, meshes, `RenderList`, the `Backend` trait, the asset name registry `Assets` | |
| `ymer-render-soft` | CPU renderer for a `RenderList` | |
| `ymer-pica` | PICA200 data conversions (pure arithmetic, testable on a desktop) | |
| `ymer-ui` | Retained-mode UI as data; depends on nothing else in Ymer | |
| `ymer-pak` | `.pak` archive format and the `AssetSource` implementations for archives and loose files | zstd, crc32fast |
| `ymer-mod` | Mod data packs | sha2, ymer-pak, image |
| `ymer-net` | WebSocket and HTTP clients | |

## Loading a game

`GameRuntime::load(source)` takes an `AssetSource` (loose files or a `.pak`) and:

1. reads and validates `game.ron` (`format`, `name`, `module`, `start_scene`,
   and the optional presentation fields below);
2. reads the module named by `module` and loads it with wasmtime, checking
   `ymer_abi_version` and calling `ymer_describe`;
3. builds a `TypeRegistry` with the built-in types plus one dynamic type per
   component in the module's description;
4. loads `start_scene` and spawns it into a new world.

The runner, headless tests and the editor's Play use this same path (Play also
layers the project's `mods/` over the game like the runner does; see
[editor.md](editor.md#play-runs-the-game-like-the-runner)).

### Presentation in `game.ron`

Optional fields, each with a default, so an older `game.ron` reads as before and
`format` stays 1. Defaults are not written back by `to_ron`. Unknown fields are
errors (also inside `window`).

```ron
GameManifest(
    format: 1,
    name: "Askr",
    module: "game.wasm",
    start_scene: "scenes/main.scene",
    // all optional:
    window: (title: "Askr", width: 1280, height: 720, resizable: true),
    texture_filter: Nearest,              // Linear (default) or Nearest (pixel art)
    clear_color: (r: 0.02, g: 0.02, b: 0.03, a: 1.0), // linear RGBA
    ui_font: Some("fonts/ui.ttf"),        // TTF/OTF in the game package
)
```

| Field | Default | Used by |
|---|---|---|
| `window.title` | `""`: the game's `name` | runner window (`AppConfig::for_game`) |
| `window.width`, `window.height` | 1280, 720 (logical points, must be > 0) | runner window |
| `window.resizable` | `true` | runner window |
| `texture_filter` | `Linear` | wgpu sampler (`Renderer::set_texture_filter`), `render_image` |
| `clear_color` | the renderer's default, `(0.02, 0.02, 0.03, 1.0)` | every frame's `RenderList`, `render_image` |
| `ui_font` | `None`: the engine font (DejaVu Sans) | the module's UI in the window and in `render_image` |

Every window field can be left out on its own (`window: (height: 600)`).
`ui_font` is read through the game's `AssetSource` (mods layered on top can
replace it); a file that is missing or not a font is logged as an error and the
engine font is used, so the game still starts.

### A frame as an image, headless

`GameRuntime::render_image(width, height) -> image::RgbaImage` draws the current
frame without a window or GPU: `build_render_list` (first camera, sprites,
meshes) rendered by `ymer-render-soft`, then the module's UI tree laid out at
`width` x `height` (UI scale 1) with `ymer-ui` and turned into screen items by the
same `UiBackend` the window uses. It honours `clear_color`, `texture_filter` and
`ui_font`. It runs no systems and creates no UI events; it only recomputes
`GlobalTransform` from `Transform`, as the window does before each frame.
PNG textures are read from the game's source on every call; `.glb` models are not
drawn (the importer needs wgpu), so a `MeshInstance` falls back to the cube.
Save the image with `image::RgbaImage::save` or `screenshot::encode_png`.

## Frame

```text
Time::tick
   -> GameRuntime::step(dt)      module systems, in system id order
   -> app schedule               animate_sprites, step_physics, propagate_transforms
   -> build_render_list          RenderList
   -> Renderer::render           GPU
```

If a module system fails (trap, out of fuel, bad output), the error is logged
once and the module stops being stepped; the window, UI and rendering keep
running so the error can be read.

## Saves and persistent data

Two separate mechanisms, both owned by the game:

- **The world.** `GameRuntime::save_scene()` returns the current world as a `Scene`: every
  entity with a component the registry knows (engine components and the module's dynamic
  ones) and the parent links. `load_scene(scene)` replaces the scene content of the world and
  leaves resources (`Time`, `Input`, the console log) alone. The new entities are spawned
  first, so a scene that fails to load (a component no module registered) leaves the world
  untouched. A game turns a `Scene` into bytes with `Scene::to_ron` and keeps them with
  storage, below. The module's own memory is not saved; a module keeps what must survive in
  components.
- **Key/value storage.** The module calls the `storage_read`, `storage_write` and
  `storage_remove` imports ([abi.md](abi.md#storage)). The host side is the `Storage` trait
  in `ymer_runtime::storage`: `FileStorage` (one file per key in `<saves>/<game name>/`,
  atomic writes, 1 MiB per value, 16 MiB per game, keys restricted to a safe character set)
  and `MemoryStorage` (the default, and the only one on wasm32). `ymer-runner` installs a
  `FileStorage` in `saves/` next to the executable with `GameRuntime::set_storage`; the
  directory is created by the first write.

## Network

A game module talks to servers through the `net_*` (WebSocket, binary frames) and `http_*`
imports ([abi.md](abi.md#network)). `game.ron` lists the schemes it may use; without the field
the module has no network:

```ron
net: ["wss", "https"],   // any of "ws", "wss", "http", "https"
```

The host side is `ymer_runtime::net`. `NetHub` holds the game module's handles, queues and
limits (4 sockets, 4 HTTP requests, 64 KiB frames, 256 frames per queue, 1 MiB responses) and
checks the scheme list; `GameRuntime` pumps it at the start and end of every frame. The
connections come from a `NetBackend`: `NativeNet` (the default, over `ymer-net`: a thread per
WebSocket and per request; `wss`/`https` need `ymer-net`'s `tls` feature) or `LoopbackNet`, an
in-memory network for tests where the test is the server (`listen`, `accept` gives a
`LoopbackPeer` to send and receive frames, `serve_http` answers requests). Clones of one
`LoopbackNet` share it, so several `GameRuntime`s can play together headless with the test as
the relay. Set it with `GameRuntime::set_net_backend`. Mod modules have no network.

## Mods

`ymer-runner` layers the packs in `mods/` over the game's `AssetSource` (`OverlayAssets`,
`ymer_runtime::mods`) before `GameRuntime::load`, so a mod can shadow scenes and assets but
never `game.ron` or the module. See [mods.md](mods.md).

## Module UI

A module with the optional `ymer_ui` export describes its UI as JSON every frame. The runtime
parses it into a `ymer-ui` document (`game_ui.rs`), `GameUiView` is the `DocumentView` the
window draws, and button clicks go back to the module in the next frame. The view forwards
the window size (`DocumentView::viewport`) so the module can lay out for it. A wrapper
installed with `DocHost::wrap_view`, like the debug console layer, must forward `viewport`
too. Format in [abi.md](abi.md#ui-export).

## The boundaries that carry everything

### The type registry

`TypeRegistry` maps a component name to function pointers: read, write, insert
default, remove (plus JSON variants of read and write). There is no reflection
and no `Any` downcasting; `register::<T>(name)` monomorphises closures into
`fn` pointers. Module components are added with `register_dynamic`, which
stores their values as typed data according to the schema.

Everything that works on components generically goes through the registry:
scene files, prefabs and the module boundary. `clear_scene` also uses it to tell
scene entities from infrastructure: in bevy_ecs 0.19 resources are stored as
components on entities, so `World::clear_entities()` would delete `Time` and
`Input` too.

### The render list

`ymer-render` never sees a `World`. It is fed a `RenderList` (view-projection,
light direction, a list of draw items). The boundary is `Backend` in `ymer-gfx`,
with two implementations: wgpu and a CPU rasteriser (`ymer-render-soft`). Both
offer the same two texture filters (`Linear`, `Nearest`); the CPU one filters in
linear light with repeat at the edges, like the GPU sampler, and defaults to
`Nearest`.

Lighting follows the list a draw item is in, not a flag on the item. `items`
(meshes, `.glb`) and `overlay_items` (editor gizmos) are shaded by the list's
`light_dir` with `ymer_gfx::shade` (a directional term plus a small sky term).
`TileLayer` entities (E-16) put their visible tiles first in `sprite_items`, below every sprite,
with tiles that share a texture next to each other. `sprite_items` and `ui_items` are unlit: a sprite is flat 2D art and is drawn at
its texture colour times `Sprite.color`, nothing else (E-32). Before E-32 the
default sun fell on sprites too, and a quad facing the camera came out at about
60 % of its texture value. The wgpu backend does this with a second fragment
entry, `fs_unlit` in `mesh.wgsl`, for the sprite pipeline; the CPU rasteriser
passes no light to the sprite pass. Lighting for 2D is planned as its own effect
(E-21), not as the sun. The PICA200 backend in `3ds/` still lights sprites and
UI per vertex; it needs an unlit path in `ymer.v.pica`.

### The wasm boundary

The module never sees the world. For each system the runtime serialises the
matching entities' components into a rows blob, calls the module, and applies the
changed rows plus a command buffer (spawn, despawn) after the call returns.
Host functions that take `&mut World` were rejected on purpose: they would need
a raw pointer in the store data and all the aliasing problems that follow. The
command buffer gives the same semantics as bevy's `Commands` without `unsafe`.
The byte layout is in [abi.md](abi.md).

The wasm engine sits behind a small trait (`engine::Guest` in `ymer-script`) with
two implementations, wasmtime and wasmi, sharing their host functions (see
[abi.md](abi.md), "Engines"). Calls run with a fuel
limit and a memory limit (defaults: 1,000,000,000 fuel per call, 256 MiB).

## Dependencies and versions

All versions are pinned in `[workspace.dependencies]` in the root `Cargo.toml`
(wgpu 30, winit 0.30, bevy_ecs 0.19, glam 0.33, wasmtime 48, ron 0.12, ...).
Upgrade wgpu and winit together, starting with wgpu.

## Profiles

```toml
[profile.dev]
opt-level = 1

[profile.dev.package."*"]
opt-level = 3
```

Dependencies are built optimised even in debug builds; otherwise naga, wgpu and
wasmtime are painfully slow.
