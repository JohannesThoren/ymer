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
| `ymer-script` | Loads and runs game modules with wasmtime; host side of the ABI | wasmtime |
| `ymer-runtime` | Window, game loop, ECS world, render list; `GameRuntime`; the `ymer-runner` binary | ymer-render, ymer-scene, ymer-ui, ymer-mod, ymer-pak, ymer-script (native only) |
| `ymer-editor` | `Project`, the `ymer` CLI, export | ymer-runtime (only the `GameManifest` type), ymer-scene, ymer-pak |
| `ymer-render` | wgpu device, render targets, meshes, textures, pipelines, asset registry, glTF import | wgpu, winit |
| `ymer-gfx` | Renderer vocabulary: vertices, meshes, `RenderList`, the `Backend` trait | |
| `ymer-render-soft` | CPU renderer for a `RenderList` | |
| `ymer-pica` | PICA200 data conversions (pure arithmetic, testable on a desktop) | |
| `ymer-ui` | Retained-mode UI as data; depends on nothing else in Ymer | |
| `ymer-pak` | `.pak` archive format and the `AssetSource` implementations for archives and loose files | zstd, crc32fast |
| `ymer-mod` | Mod data packs | sha2, ymer-pak, image |
| `ymer-net` | WebSocket and HTTP clients | |

## Loading a game

`GameRuntime::load(source)` takes an `AssetSource` (loose files or a `.pak`) and:

1. reads and validates `game.ron` (`format`, `name`, `module`, `start_scene`);
2. reads the module named by `module` and loads it with wasmtime, checking
   `ymer_abi_version` and calling `ymer_describe`;
3. builds a `TypeRegistry` with the built-in types plus one dynamic type per
   component in the module's description;
4. loads `start_scene` and spawns it into a new world.

The runner, headless tests and (in the future) the editor's Play use this same
path.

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
with two implementations: wgpu and a CPU rasteriser (`ymer-render-soft`).

### The wasm boundary

The module never sees the world. For each system the runtime serialises the
matching entities' components into a rows blob, calls the module, and applies the
changed rows plus a command buffer (spawn, despawn) after the call returns.
Host functions that take `&mut World` were rejected on purpose: they would need
a raw pointer in the store data and all the aliasing problems that follow. The
command buffer gives the same semantics as bevy's `Commands` without `unsafe`.
The byte layout is in [abi.md](abi.md).

The wasm engine sits behind a small trait (`engine::Guest` in `ymer-script`) so
it can be replaced; wasmtime is the only implementation. Calls run with a fuel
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
