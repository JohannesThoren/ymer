# Module ABI v1 (host imports v2, storage, game files, scenes, launch arguments, network)

How the runtime (`GameRuntime`) talks to a game module: Rust compiled to
`wasm32-unknown-unknown`. The runtime owns the world; the module owns the rules.
All integers are little-endian. All pointers are offsets into the module's linear
memory (`u32`). Status: draft for 2.0, subject to change until `format` 1 is released.

## Module exports

| Export | Signature | Meaning |
|---|---|---|
| `memory` | memory | The module's linear memory. |
| `ymer_abi_version` | `() -> u32` | Must return `1`. The runtime refuses other values with a clear error. |
| `alloc` | `(len: u32) -> u32` | Allocate `len` bytes; the runtime writes input here. The runtime keeps one block and reuses it for every call (it asks for a larger one when needed), so a module must not keep or free its input. |
| `dealloc` | `(ptr: u32, len: u32)` | Free a block from `alloc` or a returned blob. |
| `ymer_describe` | `() -> u64` | Returns a packed blob `(ptr << 32) \| len` holding UTF-8 JSON, a `Description`. Called once at load. |
| `ymer_run_system` | `(system_id: u32, dt: f32, ptr: u32, len: u32) -> u64` | Runs one system. Input is a rows blob at `ptr/len`. Returns a packed output blob (see below). Called once per system per frame. |
| `ymer_ui` (optional) | `(dt: f32, ptr: u32, len: u32) -> u64` | The module's UI for this frame (see "UI export"). Called once per frame after all systems. A module without it has no UI. |
| `ymer_spawned` (optional) | `(token: u32, entity: u32)` | The entity id a spawn command with a token (kind 3) got. See "Output blob". A module without it may still send kind 3; the token is then dropped. |

## `Description` (JSON)

```json
{
  "components": [
    { "name": "Health", "fields": [ { "name": "hp", "type": "f32" }, { "name": "max", "type": "f32" } ],
      "default": { "hp": 10.0, "max": 10.0 } }
  ],
  "systems": [
    { "id": 0, "name": "regen", "reads": ["Health"], "writes": ["Health"] }
  ]
}
```

`default` may be left out, `null` or partial: missing fields become zero (`0`, `false`, zero arrays).

`public` (optional, default `false`) on a component: `"public": true` lets modules that
mods ship (`mods.md`, "Mods with code") read and write it. A mod module declares it under
the name `game:<Name>` with exactly the same fields and uses that name in `reads`/`writes`.
Without `public` a mod module that names the component is disabled at load. The flag means
nothing to the game module itself; in the guest helpers it is `ModuleBuilder::public(name)`
(game side) and `ModuleBuilder::game_component(name, fields)` (mod side).

Component names must not contain `/` or `:` (the host reserves them for mod namespacing;
`game:` is the only allowed use of `:`, and only in a mod module). A mod module's own
component `Name` appears in the world, in scenes and in `save_scene` as `<mod-id>/<Name>`;
the module itself keeps using the plain name.

Field types (fixed size, 4 bytes each unless an array): `f32`, `i32`, `u32`,
`bool` (stored as `u32` 0/1), `entity` (an entity id, see "Entity references"), and
`[f32; N]`, `[i32; N]`, `[u32; N]` with `N` from 1 to 16 written as `"f32x3"`, `"i32x2"` and so on. A component's binary layout is its fields in
declaration order with no padding. A component index is its position in `components`.
Engine components (below) use the same layout rules.
A system's component list is `reads` followed by any names in `writes` not already in
`reads`; that order is the column order in the rows blob.

### Several queries per system

A system may declare `queries` instead of `reads`/`writes` (additive; `ymer_abi_version`
stays `1`):

```json
{ "id": 1, "name": "chase", "queries": [
    { "name": "hunters", "reads": ["Hunter", "Transform"], "writes": ["Transform"] },
    { "name": "prey",    "reads": ["Prey", "Transform"],   "writes": ["Prey"] } ] }
```

- Each query is one set of rows with its own column order (its `reads`, then its `writes`
  not already in `reads`), exactly like a system of the old form. The input blob holds one
  rows blob per query, in declaration order, back to back; the output blob holds the rows of
  every query in the same order and sizes, then the commands.
- A system of the old form is a system with one query (its `reads`/`writes`, unnamed): its
  blobs are unchanged. Declaring both `reads`/`writes` and `queries` is refused at load, as is
  an empty `queries` list, a query without a `name` or two queries with the same name.
- An entity may appear in several queries. Each query applies only the columns in its own
  `writes`. An entity in two queries that both write the same column is an error naming the
  system, the queries and the column (`GameRuntime::step` fails before the module is called);
  queries that write the same column but never share an entity are fine.
- Commands (spawn, despawn) are not tied to a query.

### Filters and marker components

A query (not the old form) may also have:

```json
{ "name": "living", "reads": ["Hp"], "writes": ["Transform"],
  "with": ["Alive"], "without": ["Dead"], "optional": ["Transform"] }
```

- `with`: names the entity must have; they are not sent. `without`: names it must not have.
  Both may name module or engine components. A name in `without` that is also in `reads`,
  `writes`, `optional` or `with` is refused at load.
- `optional` (at most 32 names, no duplicates): columns the entity may lack. The column order
  is `reads`, then `writes`, then `optional`, each name once. A query with `optional` puts a
  presence mask right after the entity id in every row: `u32 entity_id, u32 present_mask,
  columns...`; bit `i` is set when the entity has the `i`-th name in `optional`. An absent
  column is sent as zeros and is never written back, even if the query writes it (nothing is
  added). The mask in the output is ignored. Two queries writing the same optional column only
  clash for entities that have it.
- A query with no required component (no non-optional column and no `with`) gets every entity
  that has module components or an engine component. A system of the old form without columns
  keeps the old rule: entities with module components.
- `"required": true` on a query: when it matches no entity the runtime skips the whole system for
  that frame (nothing is encoded, no commands). Absent or `false` = always run.
- A component with no fields (`"fields": []`) is a marker: 0 bytes in rows and spawn commands
  (a spawn names its index and no bytes), `{}` in scenes and `save_scene`.

Guest side: `Query::with`, `Query::without`, `Query::optional`, `Rows::has(row, name)` (the mask for
an optional name, always true for a column or a `with` name) and `ModuleBuilder::marker(name)`.

Guest side: `ModuleBuilder::system_queries(id, name, &[Query::new("hunters").reads(..).writes(..), ..],
|dt, queries: &mut [Rows]| ..)`; `Rows::name()` and `guest::query_index(queries, "prey")` find a
query, `split_at_mut` gives two at once.

## Engine components

A system may name the runtime's own components in `reads` and `writes`. They are not
declared in `components`; the names are reserved, and a module that declares a component
with one of these names is refused at load. Layouts are fixed, little-endian, no padding,
and the field names work with `Rows::field` like any other component. A table index is
the position below and never changes; new engine components are added last.

| Index | Name | Layout (offset: field) | Bytes |
|---|---|---|---|
| 0 | `Transform` | 0: `translation` `f32x3`, 12: `rotation` `f32x4` (quaternion x, y, z, w), 28: `scale` `f32x3` | 40 |
| 1 | `Sprite` | 0: `size` `f32x2`, 8: `color` `f32x4` (r, g, b, a, linear), 24: `columns` `u32`, 28: `rows` `u32`, 32: `index` `u32`, 36: `flip_x` `bool`, 40: `flip_y` `bool` | 44 |
| 2 | `Parent` | 0: `entity` `entity` (the parent's id) | 4 |
| 3 | `Camera` | 0: `orthographic` `bool`, 4: `ortho_height` `f32`, 8: `fov_y_radians` `f32`, 12: `z_near` `f32`, 16: `z_far` `f32`, 20: `priority` `i32`, 24: `pixels_per_unit` `u32`, 28: `scale_mode` `u32` (E-34; a module without `engine_revision` sees the first 24 bytes) | 32 (24) |
| 4 | `SpriteTexture` | 0: `texture_id` `u32` (handle from `texture_id`, 0 = white) | 4 |
| 5 | `Collider` | 0: `half_extents` `f32x3`, 12: `offset` `f32x3` (box around the entity's origin) | 24 |
| 6 | `RigidBody` | 0: `velocity` `f32x3`, 12: `gravity_scale` `f32`, 16: `grounded` `bool` | 20 |
| 7 | `Ui` | 0: `source` `u32` (handle from `texture_id`, 0 = the module's `ymer_ui` tree), 4: `visible` `bool`, 8: `layer` `i32`, 12: `anchor` `u32` (0 to 8) | 16 |
| 8 | `TileLayer` | 0: `columns` `u32`, 4: `rows` `u32`, 8: `textures` `u32x16` (handles from `texture_id`, unused 0), 72: `cells` `u32x128` (one byte per cell, see "Tile layers") | 584 |

Layout revisions (E-34): a module's description may carry `"engine_revision": 1` at its top
level (next to `components` and `systems`; `ymer_core::guest` always writes it). A module
without it (`0`, every module built before E-34) gets `Camera` as 24 bytes, offsets 0 to 20 as
before, in rows and in spawn commands; a row write from it keeps the camera's
`pixels_per_unit` and `scale_mode`, and a camera it spawns has them `0`. With revision `1`
`Camera` is 32 bytes. No other layout differs. A runtime from before E-34 ignores the key, so a
module with revision `1` that names `Camera` needs a runtime with E-34.

`Sprite.texture` is a string and is not part of the `Sprite` layout: a `Sprite` write leaves it
unchanged, and a spawn without `SpriteTexture` leaves it empty. Use `SpriteTexture` (below). The sprite has no layer field.

Rules the runtime applies:

- A system's rows hold only entities that have every column, engine or module. A system that
  lists only engine components gets every entity that has them, whether or not it also has
  module components.
- Only columns named in `writes` are applied. `Transform.rotation` is normalized on write;
  a zero-length or non-finite rotation fails the system. `Sprite.columns` and `rows` are
  raised to at least 1. Nothing else is validated.
- Column order is unchanged: `reads`, then `writes` not already in `reads`, engine names
  included (`reads: ["Tag"], writes: ["Transform"]` gives Tag, then Transform).
- A module without engine names in its systems is unaffected, and `ymer_abi_version`
  stays `1`.

### Hierarchy (`Parent`)

`Parent` is the runtime's parent link (the same link scenes store as `parent`). An entity has
the column only while it has a parent, so `with: ["Parent"]` selects children and
`without: ["Parent"]` selects roots.

- Writing `Parent.entity` moves the entity under another parent; `0` detaches it (it becomes
  a root and loses the column). An id that was never handed out or whose entity is gone fails
  the system, and so does a write that would make an entity its own ancestor (checked for all
  of the system's writes together, before anything is applied). A row write never adds the
  column, so a root gets a parent only by being spawned with one (an absent `optional`
  `Parent` is not written back).
- A spawn command may carry `Parent` (index `0x8000_0002`); the parent must exist (`0` means
  none). Spawns are applied before despawns, so a child spawned under an entity that the same
  system despawns goes with it.
- Despawning an entity despawns its children, recursively. Their ids are gone too: a later
  despawn of them does nothing.

### Sprite images (`SpriteTexture`, `texture_id`)

`Sprite.texture` is a name and stays out of the `Sprite` layout; a module chooses a sprite's
image through handles instead. The import `texture_id(name_ptr, name_len) -> u32` returns a
stable handle for a file in the game (the same name always gives the same handle, from 1, for
the whole run, shared by the game's and the mods' modules). `0` is the white texture: it is the
answer for an empty name, a name that breaks the path rules of "Game files" (no trap) and a
file that does not exist (mods on top are included). The image is loaded by the renderer by
name, so a handle is only a short name for it.

`SpriteTexture` is a virtual column over `Sprite.texture`: every entity with a `Sprite` has it.
Reading gives the handle of the sprite's current texture (`0` when it has none; a name from a
scene that the module never asked for gets a handle on first read). Writing sets the sprite's
texture to the handle's name (`0` clears it); a handle that was never handed out fails the
system. A write to `SpriteTexture` wins over the unchanged texture of a `Sprite` write in the
same system. A spawn command may carry `SpriteTexture` (index `0x8000_0004`) only together
with `Sprite`; alone it fails the system. Scenes and `save_scene` still store the name.
Guest side: `ymer_core::guest::texture_id(name)`.

### Camera (`Camera`)

The camera that is drawn is the one with the highest `priority`; among equal priorities the
first one the world yields wins (as before `priority` existed, when the first camera was
drawn). The view comes from the camera entity's `Transform`, so a module pans a camera by
writing its `Transform` and zooms by writing `ortho_height` (orthographic) or `fov_y_radians`
(perspective). Writing `priority` switches cameras from the next drawn frame. Scenes store
cameras as before; `priority` is optional there and defaults to `0`.

- A spawn command may carry `Camera` (index `0x8000_0003`), usually with a `Transform`.
- Values are not validated (as for `Sprite`): a zero `ortho_height` or `z_near >= z_far` gives
  an empty picture, not an error.

Pixel perfect mode (E-34): `pixels_per_unit` > 0 on an orthographic camera turns it on (`0`,
the default and the value in older scenes, is the old behaviour). The design view is
`ortho_height * pixels_per_unit` pixels high; its width follows the window. The picture is
scaled by `scale_mode`:

- `0`, integer: the largest whole factor N >= 1 for which the design height fits the window
  (a 540 px design view is 1x in 960 x 540 and 1280 x 720, 2x in 1920 x 1080, 4x in
  3840 x 2160). A window lower than the design view gets the fraction that fits it (2/3 in
  640 x 360), so no game area is cut away. The rows above and below the design view are bars
  in `clear_color` (letterbox); the world is not drawn there, the UI is.
- `1`, fit: the fraction that fills the window's height, no bars.
- Other values count as `0`.

One world unit is `pixels_per_unit * scale` screen pixels; the camera's x and y snap to whole
screen pixels, and the window's centre is a pixel edge even in windows of odd size, so in
integer mode every whole design pixel lands on whole screen pixels. `ortho_height` then only
sets the design height (`0` or negative: scale 1, no bars). A perspective camera ignores both
fields. `screen_to_world` uses the same snapped view. The software renderer, wgpu and the
editor's Play view draw the same picture (`ymer_runtime::build_render_list_sized`,
`RenderList::scissor`).

### Physics (`Collider`, `RigidBody`)

E-15. The runtime's own physics (`docs/components.md`): a `Collider` is an axis-aligned box
(`half_extents`, `offset`, no rotation); an entity with a `Collider` and no `RigidBody` is static
geometry. In the window, `step_physics` moves every `RigidBody` after the module's systems each
frame (velocity, gravity times `gravity_scale`, then the swept move of "Collision" against static
colliders); it sets `grounded` and zeroes the velocity along an axis where the body was stopped.
`GameRuntime::step` alone (headless) does not run physics.

- Both are columns a module can read and write, filters and spawn components (`0x8000_0005`,
  `0x8000_0006`). A `Collider` write with a negative or non-finite half extent fails the system;
  nothing else is validated. Writing `grounded` does nothing lasting (physics sets it).
- A module that wants its own movement leaves `RigidBody` out and moves the entity's `Transform`
  with `move_aabb`.

### Tile layers (`TileLayer`)

E-16. A grid of images as **one** entity, for floors, walls and other backgrounds. Thousands of
tiles as entities of their own cost transforms, sorting and render list work every frame; a layer
costs only the tiles in view.

- The cells are 1 x 1 in the entity's space (scale with `Transform`), the grid is centred on the
  entity and row 0 is at the top: cell `(col, row)` has its centre at
  `(col - (columns - 1) / 2, (rows - 1) / 2 - row)`.
- `cells` is one byte per cell, row by row, four to a word with the first in the lowest bits:
  0 is empty, `n` is `textures[n - 1]`. At most 512 cells and 16 images; a grid that does not fit,
  or a cell whose image is missing, is an error from `GameRuntime::step`.
- A layer is always drawn **below every sprite**, whatever its depth. Layers are drawn in order of
  `translation.z`, lowest first. At the same depth all tiles with the same image follow each other in
  the render list, so a backend can draw them with one call per image.
- It has no part in collision. `Collider` and the collision queries see only entities with
  `Collider`.
- The runtime reads `TileLayer` in scenes with texture names
  (`"TileLayer": (columns: 2, rows: 1, textures: ["floor.png"], cells: [1, 1])`).
- Additive: a module that never names `TileLayer` sees no change. A module that does needs a runtime
  that has it (older ones refuse the module at load with the unknown name). A module cannot call a
  component of its own `TileLayer`.
- Guest side: `guest::tile_layer(columns, &textures, &cells)` gives the fields for a spawn, or
  `None` if the grid does not fit.

### Screens (`Ui`)

E-30. A screen (HUD, bag, shop, menu) is one entity with `Ui`; its whole UI tree belongs to that
entity, and the tree's nodes are not entities. The tree comes from a `.ui` file in the game
(`source`, the format is in [ui-format.md](ui-format.md)) or, when `source` is empty, from the
module's `ymer_ui` export (below). Screens can be in a scene (`"Ui": (source: "ui/hud.ui")`), are
listed in the editor's hierarchy and live view like any entity, and are switched on and off,
spawned and despawned by the module.

- `source` is a handle from `texture_id` (a handle names any file in the game, not only images):
  reading gives the handle of the screen's file (`0` for none), writing or spawning with a handle
  that was never handed out fails the system, `0` makes it a module screen. Scenes store the path.
- `visible`: a hidden screen is not drawn and takes no clicks.
- `layer`: drawing order, lower first (underneath); equal layers go in the world's entity order.
- `anchor`: where the tree's top nodes go when they set no `anchor` of their own, in the order
  `top_left`, `top_center`, `top_right`, `center_left`, `center`, `center_right`, `bottom_left`,
  `bottom_center`, `bottom_right` (0 to 8). Another value fails the system (`Ui.anchor`).
- A spawn command may carry `Ui` (index `0x8000_0007`).
- The module's `ymer_ui` tree is drawn on the first visible screen without a file. If there are
  screens without a file but all are hidden, the module tree is hidden. If there is no screen
  without a file, the module tree is drawn as before E-30: top left by default, on layer 0. A
  module that never uses `Ui` sees no change.
- Clicks on buttons and edits of text fields in file screens are reported to `ymer_ui` like those
  in the module's tree, by node id, so ids should be unique across the screens that are shown. A
  module without `ymer_ui` gets no clicks (they are dropped, not queued).
- A `.ui` file that cannot be read or is invalid is logged once as an error in the console
  (naming the file, node and field) and that screen is skipped; the frame does not fail. Files
  are read once per run.

### Entity references

A field of type `entity` holds an entity id, 4 bytes, `0` meaning none.

- Reading: a reference to an entity that no longer exists reads as `0`.
- Writing (row or spawn): `0` and the id of an entity that is gone store "none"; an id that
  was never handed out fails the system, naming the component and field.
- A `default` may only leave the field out or set it to `null`.
- Scenes store the referenced entity's scene id (`"target": 3`) or `None`, and the runtime
  remaps them when a scene is loaded (`Scene::spawn_into`, the start scene, `GameRuntime::load_scene`).
  `save_scene` writes scene ids; a reference to an entity that is not saved (for example
  outside a prefab's subtree) is written as `None`. A scene id that is not in the scene is an
  error naming the component and field.

Guest side: `FieldType::Entity`, `Value::Entity(id)` in spawns, `Rows::get_entity` and
`Rows::set_entity`.

## Rows blob (runtime to module)

```
u32 entity_count
repeat entity_count times:
    u32 entity_id            (runtime-assigned id, opaque to the module)
    for each component in the system's column order:
        component bytes      (layout from its schema)
```

Only entities that have all the system's components are included. A system with
`queries` gets one such blob per query, back to back.

Entity ids are stable: an entity keeps its id for as long as it exists, in every system,
query and frame, and in the game module and every mod module alike. Ids start at 1, are
handed out the first time an entity reaches a module and are never reused; `0` is never an
entity. Rows are in a stable order (the runtime's internal entity order), not in id order.

## Output blob (module to runtime)

Packed `(ptr << 32) | len`; the runtime reads it, then calls `dealloc`. A packed value of `0`
means the system failed inside the module (the module logs the reason): the runtime reports the
failure naming the system, reads nothing and does not call `dealloc`. `dealloc` ignores a null
pointer or a zero length.

```
rows: same size and order as the input rows blob; only components named in `writes` are applied
u32 command_count
repeat command_count times:
    u32 kind
    kind 1 (despawn): u32 entity_id
    kind 2 (spawn):   u32 component_count, then for each: u32 component_index, component bytes
                      (component_index < 0x8000_0000: index in the module's `components`;
                       component_index >= 0x8000_0000: engine table index `component_index - 0x8000_0000`,
                       e.g. 0x8000_0000 is `Transform`, 0x8000_0001 is `Sprite`)
    kind 3 (spawn with token): u32 token, then exactly as kind 2
```

Spawn handles (kind 3, additive): after the runtime has applied the system's commands, it calls
`ymer_spawned(token, entity)` once per kind 3 spawn, in command order, with the new entity's id
(stable, see "Rows blob"). This happens before the next system runs, so a later system in the
same frame and every later frame can use the id (despawn it, find it in rows, store it in a
field). Tokens are the module's own numbers; the runtime never interprets them, and reusing a
token is allowed. A trap in `ymer_spawned` fails the system. Guest side:
`Rows::spawn_with_token(token, comps)`, then `guest::spawned(token)` (keeps the entry) or
`guest::take_spawned(token)`; `declare_module!` exports `ymer_spawned`.

A despawn of an id whose entity is already gone (for example removed earlier in the frame)
does nothing; an id that was never handed out (or `0`) fails the system.

A spawn that carries `Transform` also gets a `GlobalTransform`, as in scene loading. A spawn
with only engine components gets no (empty) module data. The runtime applies row changes, then commands, after the call returns. Modules never
hold references into the world.

## UI export

`ymer_ui` is optional and additive (`ymer_abi_version` stays `1`). The runtime calls it once per
frame after the systems. The runtime draws the tree and handles input; the module only describes
what to show and reacts to clicks. Guest side: `ymer_core::guest::{Ui, UiNode, UiCtx}`,
`declare_module!(init, ui)` and `ModuleBuilder::ui`. An export with the wrong signature is refused at load.

**Input blob** (runtime to module), little-endian: `f32 width`, `f32 height` (view size in logical
points, the unit of `size`/`offset`; 0 before a window exists), `f32 scale` (window pixels per
point), `u32 click_count`, then per click `u32 len` and `len` bytes of UTF-8: the id of a button
clicked since the previous frame, in order. Then (E-13, additive; a guest that stops reading after
the clicks still works) `u32 change_count`, and per change the id and the new value of a
`text_field` the player edited since the previous frame, each as `u32 len` and UTF-8 bytes. A
field appears at most once (its latest value), in the order of its first edit. Last (additive) comes
`u32 flags`: bit 0 means that the runtime still has the tree from the module's previous answer.
Bit 1 (E-35) means that the device has a second screen, and its size follows as `f32 width`,
`f32 height` in logical points (same `scale`); without a second screen the blob ends with `flags`.
Guest side: `UiCtx::second_screen()`.

**Output blob**: packed `(ptr << 32) | len` of UTF-8 JSON, freed with `dealloc` after reading.
`len` 0 means no UI this frame. When bit 0 of `flags` was set, the module may answer with the single
byte `=` instead of a tree that is byte for byte the same as its previous one: the runtime keeps what
it has and does not parse it again. `=` without the flag is an invalid tree. The guest side does this
by itself; an older module never answers `=`, and an older runtime never sets the flag. An invalid tree is an error from `GameRuntime::step` naming the node
and field (`nodes[1].children[0] ("hp"): field "size": ...`); the previous tree stays on screen.

```json
{ "version": 1,
  "nodes": [ { "kind": "label", "id": "clock", "text": "time 3.0 s", "anchor": "top_left", "offset": [12, 10] },
             { "kind": "panel", "anchor": "bottom_left", "padding": 10, "gap": 8, "background": "#14161ccc",
               "children": [ { "kind": "bar", "value": 0.4, "size": [160, 8] },
                             { "kind": "button", "id": "reset", "text": "Reset", "size": [160, 30] } ] } ] }
```

`nodes` (required) are placed in a full-screen `stack`, each by its `anchor` (a top node without
one takes the anchor of its screen, see "Screens (`Ui`)"; without screens, `top_left`). `version` is optional
and must be 1. Unknown fields are errors (strict). Limits: 1 MiB, 2000 nodes, depth 24.

`kind`: `panel` (layout column unless `layout`), `row`, `column`, `label`, `button` (needs a non-empty
`id`), `image`, `bar`, `spacer`, `text_field` (needs a non-empty `id`). Ids that are non-empty must be
unique.

| Field | Applies to | Value |
|---|---|---|
| `id` | all | string; reported in clicks |
| `text` | label, button | string |
| `image` | image | texture name in the game package (required) |
| `value`, `fill` | bar | `value` 0 to 1 (clamped); `fill` colour (default `#4aa3df`) |
| `value`, `placeholder`, `password` | text_field | `value`: the text shown (string, default empty); `placeholder`: grey text while empty; `password`: bool, draw the text as stars |
| `layout` | panel | `column`, `row`, `stack`, `wrap`. Children of a `stack` use their `anchor` |
| `children` | panel, row, column | list of nodes |
| `anchor` | all | `top_left`, `top_center`, `top_right`, `center_left`, `center`, `center_right`, `bottom_left`, `bottom_center`, `bottom_right` (only in a `stack` parent) |
| `offset` | all | `[x, y]` points from the anchor |
| `screen` | top nodes | 0 (default) or 1, the second screen (E-35). A device with one screen draws both on it. See "Platforms" |
| `size` | all | `[w, h]`, each a number (points), `"auto"`, `"fill"` or `"50%"` |
| `padding` | all | number, `[horizontal, vertical]` or `[left, top, right, bottom]` |
| `gap`, `radius` | all | number >= 0 |
| `color`, `background` | all | text colour; background fill. `"#rrggbb"` or `"#rrggbbaa"` |
| `font_size` | all | number from 1 to 512 (default 16); every UI number must be within +-1e6 |
| `text_align` | all | `start`, `center`, `middle` |
| `align`, `justify` | all | `start`/`center`/`end`/`stretch`; `start`/`center`/`end`/`space_between` |
| `visible`, `hit_test`, `clip` | all | bool. Labels, images, bars and spacers do not take clicks by default; panels with a `background` and buttons do, and block the pointer from the game |
| `nine_slice` | all | `{ "image": name, "size": [w, h], "border": b }` background image in nine parts, sizes in image pixels |

Button defaults: background `#3d4a66`, padding `[12, 6]`, centred text, radius 4. Bar defaults:
size `[120, 10]`, background `#00000080`, radius 2. Text field defaults: background `#1c2030`,
padding `[6, 4]`, radius 3, width at least one short line.

A `text_field` (E-13) is edited by the runtime: clicking it gives it the keyboard, typing and the
editing keys change its text, and the new value is reported in the next frame's input blob (see
above; guest side `UiCtx::changed(id)`, `UiCtx::changes()`). The tree is rebuilt every frame, so
the module keeps the value and sends it back as `value`; a module that ignores the change makes the
field show its old text again. Focus follows the id across frames. While a field has the
keyboard, `text_input` returns nothing (the field takes the text); key imports are unchanged.
Guest side: `UiNode::text_field(id, value).placeholder(..).password(true)`. Headless:
`GameRuntime::queue_ui_change(id, value)` and `pending_ui_changes()`.

A tree that is a pure function of a few values need not be rebuilt every frame. Guest side:
`UiMemo::node(&key, |key| ...)` builds a node when `key` changes and otherwise returns the finished
JSON from last time.

## Host imports (module `"ymer"`)

| Import | Signature | Meaning |
|---|---|---|
| `log` | `(level: u32, ptr: u32, len: u32)` | Level 0 error, 1 warn, 2 info, 3 debug. UTF-8 text. A message is cut at 8192 bytes, at most 1000 are kept until the host collects them (the rest are counted and reported in one final warning), and the bytes cost fuel. |
| `time_seconds` | `() -> f64` | Seconds since the game started (the runtime's `Time` resource). |
| `delta_seconds` | `() -> f32` | Seconds since the previous frame; equals the `dt` passed to every system that frame. |
| `random_u32` | `() -> u32` | Next number from the runtime's PRNG (splitmix64, high 32 bits). Same seed gives the same sequence (`GameRuntime::set_seed`); the default seed is fixed, so runs are reproducible unless the seed is changed. |
| `key_down` | `(code: u32) -> u32` | 1 if the key is held down, else 0. Unknown codes give 0. |
| `key_pressed` | `(code: u32) -> u32` | 1 if the key went down this frame (no auto-repeat), else 0. |
| `mouse_position` | `(out_ptr: u32)` | Writes two little-endian `f32` (x, y in window pixels) at `out_ptr`. A pointer outside the module's memory traps. |
| `mouse_down` | `(button: u32) -> u32` | 1 if the button is held down. 0 left, 1 right, 2 middle, 3 back, 4 forward. |
| `text_input` | `(out_ptr: u32, out_cap: u32) -> i32` | E-13: the text typed since the previous frame, UTF-8 as the window system interpreted it (layout, shift, dead keys: `å` is `å`); control characters are not included. Returns its length in bytes (0 if nothing), `-2` if longer than `out_cap` (nothing written; `out_cap = 0` is a size query). Empty while a UI `text_field` has the keyboard. Editing keys are read with `key_pressed`. |
| `mouse_pressed` | `(button: u32) -> u32` | 1 if the button went down this frame, else 0. Same codes as `mouse_down`. |
| `mouse_wheel` | `(out_ptr: u32)` | Writes two `f32` (x, y): the wheel since the previous frame in lines (one notch = 1; pixel deltas from touchpads count 40 px per line). Positive y is the wheel turned up (away from the user), positive x is right. |
| `ui_has_pointer` | `() -> u32` | 1 if the pointer is over a UI node that takes clicks (the module's UI or the engine's console), else 0. Check it before reacting to clicks in the world. Headless: 0. |
| `screen_to_world` | `(x: f32, y: f32, out_ptr: u32) -> u32` | The world point under window pixel `(x, y)` (the unit of `mouse_position`). See "Pointer in the world". |
| `storage_read` | `(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32` | Reads the value stored under a key. See "Storage". |
| `storage_write` | `(key_ptr: u32, key_len: u32, val_ptr: u32, val_len: u32) -> i32` | Stores a value under a key, replacing any earlier one. See "Storage". |
| `storage_remove` | `(key_ptr: u32, key_len: u32) -> i32` | Removes a key. See "Storage". |
| `texture_id` | `(name_ptr: u32, name_len: u32) -> u32` | Stable handle for a texture file in the game, 0 = white. See "Sprite images". |
| `asset_read` | `(path_ptr: u32, path_len: u32, out_ptr: u32, out_cap: u32) -> i32` | Reads a file of the game (mods on top). See "Game files". |
| `asset_exists` | `(path_ptr: u32, path_len: u32) -> i32` | 1 if the file exists, 0 if not. See "Game files". |
| `asset_list` | `(prefix_ptr: u32, prefix_len: u32, out_ptr: u32, out_cap: u32) -> i32` | The files whose path starts with a prefix. See "Game files". |
| `scene_load` | `(path_ptr: u32, path_len: u32) -> i32` | Replace the scene at the end of the frame. See "Scenes". |
| `scene_save` | `(path_ptr: u32, path_len: u32) -> i32` | Save the world as a scene to `storage:<key>` at the end of the frame. See "Scenes". |
| `scene_spawn` | `(path_ptr: u32, path_len: u32, parent: u32) -> u32` | Instantiate a scene (prefab) under `parent`; the id its first root gets, 0 on error. See "Scenes". |
| `scene_current` | `(out_ptr: u32, out_cap: u32) -> i32` | The loaded scene's path. See "Scenes". |
| `launch_arg` | `(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32` | A launch argument's value. See "Launch arguments, wall clock and platform". |
| `unix_seconds` | `() -> u64` | Wall clock: whole seconds since 1970-01-01 UTC, unlike `time_seconds` (game time). |
| `platform` | `() -> u32` | 0 unknown, 1 native (window or headless), 2 web, 3 Nintendo 3DS. |
| `net_connect` | `(url_ptr: u32, url_len: u32) -> u32` | Open a WebSocket; a handle, 0 if refused. See "Network". |
| `net_state` | `(handle: u32) -> u32` | 0 connecting, 1 open, 2 closed, 3 error. See "Network". |
| `net_send` | `(handle: u32, ptr: u32, len: u32) -> i32` | Queue one binary frame. See "Network". |
| `net_recv` | `(handle: u32, out_ptr: u32, out_cap: u32) -> i32` | Take the next received frame. See "Network". |
| `net_close` | `(handle: u32)` | Close the connection and free the handle. See "Network". |
| `http_start` | `(method_ptr, method_len, url_ptr, url_len, headers_ptr, headers_len, body_ptr, body_len: u32) -> u32` | Start an HTTP request; an id, 0 if refused. See "Network". |
| `http_poll` | `(id: u32, out_ptr: u32, out_cap: u32) -> i32` | The response (status and body) once it has arrived. See "Network". |
| `http_cancel` | `(id: u32)` | Forget a request. See "Network". |
| `overlap_aabb` | `(x: f32, y: f32, hx: f32, hy: f32, out_ptr: u32, out_cap: u32) -> i32` | Colliders overlapping a box. See "Collision". |
| `raycast` | `(ox: f32, oy: f32, dx: f32, dy: f32, max_dist: f32, out_ptr: u32) -> u32` | The nearest collider along a ray. See "Collision". |
| `move_aabb` | `(x: f32, y: f32, hx: f32, hy: f32, dx: f32, dy: f32, out_ptr: u32) -> i32` | Swept move of a box against static colliders. See "Collision". |
| `mods_list` | `(out_ptr: u32, out_cap: u32) -> i32` | Every mod the runner found, as JSON. See "Mods". |
| `mods_digest` | `(out_ptr: u32) -> u32` | SHA-256 over the active mods (32 bytes at `out_ptr`); returns how many are active. See "Mods". |
| `mods_set_enabled` | `(id_ptr: u32, id_len: u32, on: u32) -> i32` | Turn a mod on or off from the next start. See "Mods". |

`GameRuntime::step(dt)` advances the `Time` resource by `dt` itself, then takes the snapshot, so
`time_seconds` includes the current frame's `dt`. A host that ticks `Time` from the wall clock
(the window) calls `step_ticked` instead. Input and time are a snapshot taken once per `step`: every system in a frame sees the same
values. A module declares only the imports it calls; it never has to import all of them.
Importing anything not listed here is rejected at load.

### Storage

Persistent key/value storage for saves and settings; the runtime never interprets the bytes.
Additive: `ymer_abi_version` stays `1`. Host side: `ymer_runtime::storage::Storage`
(`FileStorage`, one file per key in a directory per game, written atomically; `MemoryStorage`
for tests and wasm). A game gets a `MemoryStorage` until the host calls
`GameRuntime::set_storage`; `ymer-runner` uses a `FileStorage` in `saves/<game name>/` next to
the executable. Guest side: `ymer_core::guest::storage::{read, write, remove}`.

Keys are UTF-8, 1 to 128 bytes of `A-Z a-z 0-9 . _ -`, not starting with `.`. Anything else
(including `/`, `\` and `..`) is refused, so a key cannot reach outside the game's storage.
A value is at most 1 MiB (1 048 576 bytes); all values of one game together at most 16 MiB.

Return codes (all `i32`):

| Code | Meaning |
|---|---|
| `>= 0` | Success. `storage_read`: the value's size in bytes, which were written to `out_ptr`. `storage_write`: 0. `storage_remove`: 1 if the key existed, 0 if not. |
| `-1` | `storage_read` only: no value under that key. |
| `-2` | `storage_read` only: the value is larger than `out_cap`; nothing was written. |
| `-3` | Invalid key (also a key that is not UTF-8). |
| `-4` | Value larger than 1 MiB. |
| `-5` | The write would take the game's storage over 16 MiB. |
| `-6` | The storage failed (disk error), or the host has none. |

Size convention for `-2`: call `storage_read` again with `out_cap = 0` (`out_ptr` is ignored).
Nothing is written, and the return value is the value's size (or `-1`, `-3`, `-6` as above); then
allocate that many bytes and read again. The value can change between the two calls only if the
module itself wrote in between; calls within one system run are not interleaved with the host.
Lengths are checked before any byte is copied (a key over 128 bytes gives `-3`, a value over 1 MiB gives `-4`), and the bytes copied cost fuel (1 per byte). A pointer range outside the module's memory traps, as for `mouse_position`. Writes take effect
at once; the host does not buffer them until the end of the frame.

### Game files

Read-only access to the game's own files (E-2), for data a module loads itself: levels,
tables, dialogue. Additive: `ymer_abi_version` stays `1`. The files are the game's
`AssetSource` (the `.pak` or the game directory) with active mods on top, so a mod that
replaces a file is what the module reads. Host side: `HostApi::asset_read`/`asset_exists`/
`asset_list`, answered by `GameRuntime` from `GameRuntime::source()`; mod modules see the same
files. Guest side: `ymer_core::guest::assets::{read, read_to_string, exists, list}`.

Paths are relative, use `/`, and are 1 to 256 bytes of UTF-8 with no empty part, no `.` or
`..` part, and no `\`, `:` or control characters (`levels/1.json`, not `./levels/1.json`,
`/levels/1.json` or `levels//1.json`). The `asset_list` prefix is a plain string prefix: it may
be empty (every file) and may end with `/` (`levels/` lists that folder and below; `levels/l`
lists `levels/lava.json` too).

| Code | Meaning |
|---|---|
| `>= 0` | `asset_read`: the file's size, written to `out_ptr`. `asset_exists`: 1 or 0. `asset_list`: the number of bytes written: the matching paths, sorted and without duplicates, each followed by a NUL byte. |
| `-1` | `asset_read` only: no such file. |
| `-2` | `asset_read`, `asset_list`: larger than `out_cap`; nothing was written. |
| `-3` | Invalid path or prefix (also one that is not UTF-8 or longer than 256 bytes; checked before any copy). |
| `-4` | `asset_read` only: the file is larger than 64 MiB. |

`out_cap = 0` is a size query, as for `storage_read`. Bytes copied in either direction cost fuel
(1 per byte); a pointer range outside the module's memory traps. A host without files (a
`GameModule` with no host set) answers `-1`, `0` and an empty list.

### Scenes

E-10, additive: every level, menu and run can be a scene that the module switches to. A scene path
is either a scene file of the game (the path rules of "Game files"; mods on top) or
`storage:<key>` for a scene that `scene_save` wrote to the game's storage (the key rules of
"Storage"; a mod module's keys are under its own prefix, as for `storage_*`). `:` never occurs in
a file path, so the two forms cannot be confused. The file is read and parsed when the import is
called, so a missing or broken file is reported to the module at once.

| Import | When it takes effect | Returns |
|---|---|---|
| `scene_load` | At the end of the frame, after every system (game and mods) and `ymer_ui`: the world's scene content is replaced as by `GameRuntime::load_scene` (resources stay). The last `scene_load` of a frame wins. | `0` queued, `-1` no such file or key, `-3` invalid path, `-5` not a scene, `-6` storage failure. |
| `scene_save` | At the end of the frame, before a `scene_load` of the same frame: the world as `GameRuntime::save_scene` gives it, as RON, written to the key. Only `storage:<key>` is accepted. | `0` queued, `-3` invalid path (also a file path). |
| `scene_spawn` | Right after the calling system's commands (and `ymer_spawned` calls), before the next system (called from `ymer_ui`: at the end of the frame, before saves): the scene's entities are spawned with their scene ids remapped (`Scene::spawn_into`), and every root (entity without `parent`) is put under `parent`. | The entity id the scene's first root gets, reserved at once; it reads as gone until the next system. `0` if the path is invalid or missing, the file is not a scene, the scene has no entities, or `parent` was never handed out. |
| `scene_current` | Now. | The path of the loaded scene (the start scene, then the path of the last `scene_load` that worked, `storage:<key>` included) with the `storage_read` size convention (`out_cap = 0` asks for the size, `-2` too small). `GameRuntime::load_scene` from Rust does not change it. |

A request that fails when it is applied does not stop the game: a scene with a component no module
has registered is refused and the world stays as it was (no half-spawned entities), a save larger
than a storage value (1 MiB) or over the quota is not written, and a `scene_spawn` whose parent is
gone by then spawns nothing (as if it had been despawned with the parent). Each such failure is an
error in the log and in the console (source `runtime`); the module can check `scene_current`. A
frame that fails (`GameRuntime::step` returns an error) drops its requests. Host side:
`GameRuntime::current_scene`. Guest side: `guest::scene::{load, save, spawn, current}`.

### Pointer in the world

E-14, additive. `screen_to_world` goes through the active camera, the one that is drawn (highest
`priority`, see "Camera"), with the camera's transform taken from its `Transform` and its
parents' at the start of the frame (so a camera moved since the last drawn frame counts where it
is now). It writes three `f32` (x, y, z) at `out_ptr` and returns 1: the point where the line
through the pixel meets the plane z = 0, which for a 2D game (an orthographic camera looking
along -z) is the world x, y under the pixel. If that line is parallel to the plane, the point on
the near plane is written. It returns 0 and writes nothing when there is no camera, the window
has no size yet (headless runs without `ymer_core::Screen`), or `x`/`y` is not finite. The
aspect ratio is the window's (`Screen`). Like the other input imports the answer is part of the
frame snapshot. A pointer range outside the module's memory traps.

Guest side: `guest::mouse_pressed`, `guest::mouse_wheel`, `guest::ui_has_pointer`,
`guest::screen_to_world`.

### Launch arguments, wall clock and platform

E-18, additive. `launch_arg` returns the value of a launch argument: on the command line
`ymer-runner [PATH] --level forest-2 --name=Åsa --debug`, on the web the page's
`?level=forest-2&debug` (`LaunchArgs::from_query`). A `--key` takes the next argument as its
value unless that one starts with `--` or there is none: then the value is empty (a flag). The
last value of a repeated key wins; the runner's own `--no-mods` and `--help` are never game
arguments. Host side: `GameRuntime::set_launch_args` (tests set them this way),
`ymer_runtime::launch::{LaunchArgs, parse_runner_args}`. Guest side: `guest::launch_arg(key)`,
`guest::unix_seconds()`, `guest::platform()`.

Keys are 1 to 64 bytes of `A-Z a-z 0-9 _ - .`, not starting with `-` or `.` (the runner refuses
other keys at start). Return codes: the value's length in bytes (written to `out_ptr`; `0` for a
flag), `-1` no such argument, `-2` larger than `out_cap` (nothing written; `out_cap = 0` is a
size query as for `storage_read`), `-3` invalid key (checked before any copy). Bytes copied cost
fuel; a pointer range outside the module's memory traps.

`unix_seconds` and `platform` are part of the frame snapshot: every system in a frame sees the
same `unix_seconds`. Use it for timestamps on saves, never for game logic that must replay
(`time_seconds` and `random_u32` are reproducible, the wall clock is not). A host that does not
know answers `0` to both.

### Platforms

E-35, additive. A game can carry its own version of a file for a platform, under the same name:
`platform/<name>/<path>` is read before `<path>`. Because `ymer export` packs the project's
directories one by one, the version may also be inside the top directory:
`assets/platform/3ds/art/a.png` stands in for `assets/art/a.png`, and
`scenes/platform/3ds/run.scene` for `scenes/run.scene` (if both forms exist, the first wins). The
rule covers everything the runtime reads: `game.ron`, scenes, textures, `asset_read`,
`asset_exists` and `asset_list` (which gives the plain names, once each, and no other platform's
files). The only name today is `3ds`; native has none, so the plain files are the desktop's. Host
side: `GameRuntime::load_for_platform`, `ymer_game::platform`.

On a device with two screens (`GameRuntime::set_second_screen`) top UI nodes with `screen: 1` are
drawn on the second one, which on the 3DS is also the touch screen: `mouse_position` is then in the
second screen's pixels, and `ui_has_pointer` is always 1, so a tap never hits the world.

A module may declare one linear memory, at most 4 tables of at most 100000 elements in total
each, and is instantiated once; more is refused at load.

### Network

E-11 and E-12, additive. A game module talks to servers with WebSockets (binary frames) and
HTTP. Nothing is allowed unless `game.ron` lists the scheme: `net: ["ws", "wss", "http",
"https"]` (any subset; `ws`/`wss` for `net_connect`, `http`/`https` for `http_start`). Without
`net` every `net_connect` and `http_start` returns 0. Mod modules have no network: the calls
answer as for an unknown handle. Host side: `ymer_runtime::net` (`NetHub`, `NetBackend`,
`NativeNet`, `LoopbackNet`), `GameRuntime::set_net_backend`.

Nothing blocks. The runtime moves data between the network and the module's queues at the start
and at the end of every frame (after the UI): a frame sent during frame N leaves at the end of
N, a frame that arrived before frame N starts can be read during N.

URLs are UTF-8, 1 to 2048 bytes, `scheme://rest` with a non-empty rest that does not start
with `/`, and no whitespace or control characters; the scheme is matched without regard to
case. A URL that breaks these rules is refused (0) like a scheme that is not listed.

Limits: at most 4 open handles and 4 HTTP requests at a time per game; a frame and a request
body at most 64 KiB (65 536 bytes); at most 256 frames waiting in each direction per handle; a
headers JSON at most 16 KiB; a method at most 16 bytes; a response body at most 1 MiB. Lengths
are checked before anything is copied, and the bytes copied in either direction cost fuel (1 per
byte). A pointer range outside the module's memory traps.

**WebSocket.** `net_connect` returns a new handle (from 1, never reused in a run) and starts
connecting; failures (refused, TLS, lost connection) show up later as state 3. It returns 0 if
the URL or scheme is refused or all 4 handles are in use. `net_state`: 0 connecting, 1 open, 2
closed (also a handle that was never handed out or was closed with `net_close`), 3 error.
`net_close` closes the connection and frees the handle at once; frames still queued are dropped.
A connection that ended (state 2 or 3) keeps its handle until `net_close`, and the frames that
arrived before the end can still be read.

| `net_send` | Meaning |
|---|---|
| `0` | Queued. Frames sent while connecting are kept and sent once the connection opens. |
| `-3` | Unknown handle. |
| `-4` | The frame is larger than 64 KiB (checked before the copy). |
| `-5` | 256 frames are already waiting to be sent. |
| `-6` | The connection is closed or failed. |

`net_recv` returns the length of the next received frame and removes it from the queue (`0` is
a valid empty frame), `-1` if none is waiting, `-2` if it is larger than `out_cap` (the frame
stays; `out_cap = 0` is a size query as for `storage_read`), `-3` for an unknown handle. A
server frame over 64 KiB, or a frame arriving when 256 are already waiting unread, puts the
connection in state 3 and closes it; the frames already queued stay readable. Text frames from
the server are ignored.

**HTTP.** `http_start` takes the method (1 to 16 upper-case ASCII letters: `GET`, `POST`, ...),
the URL, the headers as a UTF-8 JSON object of strings (`{"Content-Type": "application/json"}`;
length 0 means none; names are HTTP tokens, values have no control characters but tab) and the
body (length 0 means none). It returns a new id (from 1, never reused), or 0 if anything is
invalid, the scheme is refused or 4 requests are pending. A status such as 404 or 500 is a
response, not a failure.

| `http_poll` | Meaning |
|---|---|
| `>= 4` | Done: the blob's length. The blob is `u32` status (little-endian) followed by the body; it was written to `out_ptr` and the id is freed. |
| `-1` | Still pending. |
| `-2` | The blob is larger than `out_cap`; nothing was written and the response stays (`out_cap = 0` is a size query). |
| `-3` | Unknown id (never handed out, already taken, cancelled or failed earlier). |
| `-7` | The request failed: no connection, timeout (10 s on native), or a body over 1 MiB. The id is freed. |

`http_cancel` forgets the request at once; its response is dropped when it arrives. Unknown ids
are ignored.

Guest side: `guest::net::{connect, state, send, recv, close}` (`NetState`, `SendError`,
`MAX_FRAME_BYTES`) and `guest::http::{start, poll, cancel}` (`Response`, `Poll`; headers are
given as name/value pairs and sent as the JSON object). On native, `guest::test_host` answers
(`net_schemes`, `net_sockets`, `http_requests`, `http_results`).

### Collision

E-15, additive. Three queries over the colliders (every entity with a `Collider`, engine
component 5) in the x/y plane; z is ignored. A box is placed at the entity's position from its
`Transform` and its parents' (as physics sees `GlobalTransform`) plus `offset`, ± `half_extents`
(x, y). Host side: `ymer_runtime::collision::CollisionWorld`, `GameRuntime::collision_world`,
`GameRuntime::entity_id`. Guest side: `guest::physics::{overlap_aabb, raycast, move_aabb}`.

**Determinism.** The queries see a snapshot of the colliders taken once at the start of every
frame (like input and time): every system in a frame, game and mods, sees the same colliders, and a
collider spawned, moved or removed during the frame counts from the next frame. The queries
change nothing. They are pure functions of the snapshot and the arguments: within a frame the same
call gives the same answer bit for bit, however often it is made, and the answer does not depend on
the order in which the colliders were created or stored (they are sorted by entity id and ties are
broken by the lowest id). So a module can call `move_aabb` again and again from its own positions to
predict or replay movement in a network game, without touching the world. All arithmetic is
IEEE `f32` in a fixed order; two machines running the same wasm module on the same snapshot get the
same bits.

Invalid arguments (any value not finite, a negative half size, a zero direction, a negative
`max_dist`) never reach the host: `overlap_aabb` and `move_aabb` return `-3`, `raycast` returns 0.
Each query costs fuel per collider in the snapshot, and the bytes written cost fuel. A pointer range
outside memory traps.

| Import | Answer |
|---|---|
| `overlap_aabb` | The entity ids, ascending, of the colliders whose box overlaps the box `(x, y)` ± `(hx, hy)`; touching edges do not count. As many ids (`u32` each) as fit in `out_cap` bytes are written at `out_ptr`; the return value is the number of hits, also when not all were written (call again with `4 * n` bytes; `out_cap = 0` asks for the count). |
| `raycast` | The nearest collider hit by the ray from `(ox, oy)` in the direction `(dx, dy)` (normalized by the host) within `max_dist`. Boxes that contain the origin (edges included) are skipped, so a figure can cast from its own centre; grazing an edge counts as a hit. Equal distances: the lowest id. Returns the entity id and writes 24 bytes: `u32` entity, `f32` distance, `f32` x, y of the point, `f32` x, y of the normal (out of the side that was hit; x at a corner). Returns 0 and writes nothing on a miss. |
| `move_aabb` | Moves the box `(x, y)` ± `(hx, hy)` by `(dx, dy)` against static colliders (no `RigidBody`), x first and then y, and stops flush against the nearest one in the way. The move is swept: a box that would pass through a thin wall in one step stops at it. A collider the box already overlaps does not stop it (it can move out). Writes the new centre (two `f32`) at `out_ptr` and returns the contact bits: 1 stopped towards -x, 2 towards +x, 4 towards -y (standing on something), 8 towards +y. This is the same code (`ymer_core::physics::move_box`) that `step_physics` uses for bodies. |

### Mods

E-17, additive. A game module can show the player's mods, compare the active set with another
player before a network game, and turn mods on or off. Host side: `ymer_runtime::mods`
(`ModInfo`, `mods_digest`, `mods_list_json`, `ModChoices`, `ModSettings`, `FileModChoices`),
`GameRuntime::set_mod_catalog`, `mod_catalog`, `set_mod_choices`; `runner::prepare_mods`.
Guest side: `guest::mods::{list, list_json, digest, set_enabled}` (`ModEntry`, `ModsError`).

`mods_list` writes a UTF-8 JSON list sorted by id, one object per mod the runner found in
`mods/` (turned-off mods included), with the `storage_read` size convention (`out_cap = 0` asks
for the size, `-2` too small):

```json
[{"active":true,"digest":"9f86…(64 hex digits)","enabled":true,"id":"bob","version":"1.2"}]
```

`active`: loaded in this run (its files are layered over the game, its module runs).
`enabled`: loaded at the next start; equal to `active` until `mods_set_enabled` changes it. Key
order is not part of the ABI. Without a runner list (a `GameRuntime` loaded from Rust) the list
is the mods the runtime was loaded with, all active; without mods it is `[]`.

`mods_digest` writes 32 bytes at `out_ptr` and returns the number of active mods: SHA-256 over
the active mods sorted by id, each as its id's length (`u64` little-endian), the id and its
`ModPack::digest` (SHA-256 over the mod's sorted files). The order the file system lists the
mods in therefore never matters; turned-off mods do not count. With no active mods it is
SHA-256 of nothing (`e3b0c442…b855`, `ymer_script::EMPTY_MODS_DIGEST`). The digest describes
the run: `mods_set_enabled` does not change it. A pointer range outside memory traps.

`mods_set_enabled(id, on)` (`on` nonzero = on) stores the choice for the next start; the running
game is unchanged. Ids are 1 to 64 bytes of `a-z 0-9 _ -` (checked before the copy). Returns `0`
stored (also when nothing changed), `-1` no listed mod with that id, `-3` invalid id, `-6` the
choice could not be stored (disk error, a host without a store) or the caller is a mod module
(mods cannot turn mods on or off; they may call `mods_list` and `mods_digest`). `ymer-runner`
stores the choices in `saves/<game name>.mods.json` (`{"disabled": ["id", ...]}`; a mod not
named there is on, so a new mod in `mods/` loads without being turned on), skips turned-off mods
at start and still lists them. `--no-mods` loads, lists and stores nothing.

### Audio

E-20, additive. Two imports start and stop sounds; they have no result, so they never change
what a replay does (a replay is silent). A sound is a 16-bit PCM WAV file (mono, or stereo that is
mixed down) in the game's files, for example `audio/theme.wav`. Guest side:
`guest::audio::{play, stop, CHANNELS}`. Host side: `ymer_script::HostApi::{audio_play,
audio_stop}`, `GameRuntime::take_audio` (the queued `ymer_game::audio::AudioCommand`s) and
`ymer_game::audio::{AudioPlayer, Mixer}` (WAV decoding and a mono 16-bit mixer that a platform
reads buffers from).

`audio_play(channel, path_ptr, path_len, volume_pct, looping)`: plays the file on `channel`
(0 to 15) and replaces what plays there. `volume_pct` is 0 to 100 (larger values are clipped to
100); `looping` nonzero repeats until stopped. Playing the same looping file again on the same
channel only changes its volume, so music can be asked for on every room load without
restarting. `audio_stop(channel)` silences a channel. A path that breaks the file path rules, a
channel of 16 or more, a missing file and a file that is not 16-bit PCM WAV are ignored (the
host logs the last two). The host keeps at most 256 queued calls between two
`take_audio` calls; later ones are dropped.

### Key codes

Stable: a code is never reused or changed; new keys get new codes. 0 is never a key.
Guest side: `ymer_core::guest::Key`, host side: `ymer_core::keys`. The host matches the
`KeyboardEvent.code` names that `Input` uses.

| Codes | Keys |
|---|---|
| 1 to 26 | `A` to `Z` (`KeyA` to `KeyZ`) |
| 30 to 39 | `0` to `9` (`Digit0` to `Digit9`) |
| 40, 41, 42, 43 | `ArrowLeft`, `ArrowRight`, `ArrowUp`, `ArrowDown` |
| 50 | `Space` |
| 51 | `Enter` (also `NumpadEnter`) |
| 52 | `Escape` |
| 53 | `Shift` (`ShiftLeft` or `ShiftRight`) |
| 54 | `Ctrl` (`ControlLeft` or `ControlRight`) |
| 55, 56, 57, 58, 59 | `Backspace`, `Tab`, `Delete`, `Home`, `End` (E-13) |
| 60 to 71 | `F1` to `F12` (E-13; `ymer-runner` also takes a screenshot on `F12`) |
| 72 to 81 | `Numpad0` to `Numpad9` (E-13) |

`key_pressed` is true again for held editing keys when the window system repeats them
(`Input::repeat`), so a held Backspace in a module's own text box keeps deleting.

## Engines

The ABI does not depend on the wasm engine. `ymer-script` has two, behind the same internal
`Guest` trait and with the same host functions (`crates/ymer-script/src/engine/host_fns.rs` is
compiled against both): **wasmtime** (cargo feature `wasmtime`, default; JIT, desktop) and
**wasmi** (feature `wasmi`; a pure-Rust interpreter for platforms without JIT such as the
Nintendo 3DS). `ymer_script::WasmEngine` selects one: `Wasmtime`, `Wasmi` (the whole module is
translated at load) or `WasmiLazy` (each function is translated on its first call: faster start,
the first calls pay). `WasmEngine::default()` is wasmtime when it is built in, otherwise
`WasmiLazy`; the environment variable `YMER_WASM_ENGINE` (`wasmtime`, `wasmi`, `wasmi-lazy`)
overrides it, so that a whole test suite can be run on the other engine.
`GameRuntime::load_with_engine` loads the game and its mod modules with a chosen engine.

Same on both: exports and imports, traps (a trap or exhausted fuel fails the call, the next call
starts with a full budget), the memory limit (`Limits::max_memory_bytes`, one memory, at most 4
tables of 100 000 elements; a refused `memory.grow` returns -1), the host's copy charges and the
module's results (proved for Askr by `ymer-runtime`'s test `engine_parity`: 300 frames with the
same world state, and a recording replayed byte for byte). Different: **fuel is the engine's own
measure.** wasmtime charges about one unit per wasm operator; wasmi charges its own costs (for
Askr about 3.3 times as many units per frame). A module that is near `Limits::fuel` on one engine
can run out on the other. With `WasmiLazy`, translating a function on its first call costs time
but no fuel.

`ymer_script::trace` records a module's calls and the host's answers
(`GameModule::start_trace`) and replays them against a freshly loaded module without a world
(`trace::replay`); the 3DS test bench uses it to measure the module's share of a frame.

## Versioning

Engine components in system lists and spawn commands are additive in the same way: a v1 module
that does not name them loads and runs unchanged. Host imports are additive, the storage, network, collision and mods imports
included. `ymer_abi_version` is still `1`: a module built against v1 (only
`log`) loads and runs unchanged, and a module that uses the v2 imports above also reports
`1`. There is no feature export; the runtime always provides every import listed here.
E-34 grew `Camera` from 24 to 32 bytes without a bump: the runtime picks the layout per
module from `engine_revision` (see "Engine components"), so a v1 module built before it runs
unchanged.
A future incompatible change (changed signature, changed layout) would bump
`ymer_abi_version` and be refused by older runtimes with a clear error.
