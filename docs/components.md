# Components

Built-in components are registered by `register_builtin_types` in `ymer-scene`
under the names below. The module's own components are described at the end.

## Built-in

### `Transform`

Local transform relative to the parent, or to the world for a root.

```ron
(translation:(0.0,0.5,0.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0))
```

The rotation is a quaternion `(x, y, z, w)`.

### `GlobalTransform`

World transform, computed by `propagate_transforms` every frame. It is never
saved and must not be written to; change `Transform` instead. (It is not a
registered component name.)

### `MeshInstance`

What to draw.

```ron
(mesh:"builtin/cube",texture:"textures/brick.png",color:(r:1.0,g:1.0,b:1.0,a:1.0))
```

`mesh` and `texture` are asset names. Built-in meshes are `builtin/cube` and
`builtin/plane`. Imported glTF meshes are named `"{path}#{mesh name}"`, for
example `"models/robot.glb#Head"`; textures are named by their path, or
`"{glTF path}#tex{index}"` for textures embedded in a glTF file. An empty
texture string gives a white pixel, that is, plain colour. Unknown names fall
back to the cube and to white, so a scene with a typo still opens.

### `Sprite`

A 2D sprite, drawn as a quad in the XY plane. Transparency is respected, and
sprites are drawn after all opaque geometry. Sprites are unlit: the directional
light that shades meshes does not fall on them, so a sprite shows its texture
colour times `color` exactly, in both renderers.

Fields: `texture` (name, empty for a plain colour square), `size` (world units),
`color`, `columns` and `rows` (spritesheet grid, default 1x1), `index` (which
cell, row by row from the top), `flip_x`, `flip_y`.

### `SpriteAnimation`

Steps `Sprite::index` forward. Fields: `fps` (default 8), `frames` (0 means all
cells), `playing` (default true). `timer` is runtime state and is not saved.
Needs a `Sprite` on the same entity.

### `Camera`

```ron
(fov_y_radians:1.0471976,z_near:0.1,z_far:1000.0)
```

Also `orthographic` (bool, default false) and `ortho_height` (world units of
vertical view when orthographic, default 10) for 2D. The view is taken from the
entity's `GlobalTransform`. The camera with the highest `priority` (i32, default 0)
is used; among equals the first.

Pixel perfect mode (E-34), for an orthographic camera: `pixels_per_unit` (u32,
default 0 = off) and `scale_mode` (u32, default 0). With `pixels_per_unit` N the
design view is `ortho_height * N` pixels high and as wide as the window allows;
one world unit is N design pixels, and the camera's x and y snap to whole screen
pixels. `scale_mode` 0 (integer) shows the design view at the largest whole
factor that fits the window's height (2x, 3x ... on larger screens), or at the
fraction that fits when the window is lower than the design view (nothing of the
design height is cut away); rows left over are bars in `clear_color`. `scale_mode`
1 (fit) scales by the fraction that fills the window's height. Example, 64 px
tiles and a 720 px design height: `pixels_per_unit: 64, ortho_height: 11.25`.

### `Name`

A readable name (`EntityName` in Rust, `"Name"` in files).

### `Collider` and `RigidBody`

Physics is deliberately small and deterministic: swept AABB, resolved one axis
at a time. A `Collider` is an axis-aligned box (`half_extents`, `offset`). An
entity with a `Collider` and no `RigidBody` is static geometry. A `RigidBody`
has `velocity`, `gravity_scale` (default 1; 0 floats) and `grounded` (set by the
physics step each frame; writing it does nothing). Collision is AABB without
rotation. The `Gravity` resource defaults to `(0, -20, 0)`; `ymer-runner` inserts
it if the game world has none.
The move is continuous (a fast body stops at a thin wall instead of passing
through) and stops flush; `ymer_core::physics::move_box` is the move itself, and a
game module reaches the same move through `move_aabb` (`abi.md`, "Collision").
Modules read and write both components as engine components 5 and 6.

### `Ui`

A screen: one entity that owns a whole UI tree (E-30). `source` is a `.ui` file
in the game ([ui-format.md](ui-format.md)); empty means the module's `ymer_ui`
tree. `visible` (default true), `layer` (drawing order, lower first, default
0) and `anchor` (where top nodes without their own anchor go, default
`top_left`).

```ron
"Ui": (source: "ui/hud.ui", layer: 1, anchor: top_left)
```

Modules read and write it as engine component 7 ([abi.md](abi.md), "Screens").

### Hierarchy

`ChildOf` and `Children` come from bevy_ecs. They are written to scene files as
`parent:` on the entity.

## Resources

| Resource | Contents |
|---|---|
| `Time` | `delta_seconds`, `elapsed_seconds`, `frame`. `advance_by` steps manually for deterministic tests |
| `Input` | Keys and mouse. `end_frame()` clears one-shot events |
| `ConsoleLog` | The log lines shown by the debug console; module `log` calls end up here |
| `Screen` | Render surface size in pixels (set by the app every frame) |
| `Gravity` | World gravity |

A module does not read these resources directly. It gets `dt` with every system
call, and time, random numbers and input through host imports; see
[abi.md](abi.md) for the current list.

## Module components

A module declares its components in `ymer_describe` (with the `guest` helpers:
`ModuleBuilder::component`). Each has a name, an ordered list of fields, and a
default value. Field types are `f32`, `i32`, `u32`, `bool`, and fixed arrays
`f32xN`, `i32xN`, `u32xN` with N from 1 to 16. Every field is 4 bytes per
element, with no padding.

The runtime registers each one as a dynamic type, so scenes can store them under
the `dynamic:` key ([scene-format.md](scene-format.md)) and they can be read and
written by name through the registry (`read_json`, `write_json`,
`insert_default`, `remove`). Names must be unique and must not collide with
built-in names.

## Registering a native component (engine side)

Components that belong to the engine itself (not to a game) are registered in
Rust. A type needs `Component`, `Serialize`, `Deserialize`, `Default` and `Clone`:

```rust
registry.register::<Health>("Health");
```

Games do not do this; they declare components in their module.
