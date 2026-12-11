# Scene format

A scene is a readable, writable state of the world in RON: a list of entities,
each with built-in components and, optionally, components defined by the game
module. Prefabs use the same format.

```ron
Scene(
  entities: [
    SceneEntity(
      id: 2,
      parent: 1,
      components: {
        "Name": ("Crate"),
        "Transform": (translation:(0.0,0.5,0.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0)),
        "MeshInstance": (mesh:"builtin/cube",texture:"",color:(r:0.9,g:0.9,b:0.95,a:1.0)),
      },
      dynamic: {
        "Health": {"hp": 10.0, "max": 10.0},
      },
    ),
  ],
)
```

- `id` is local to the file; it is not an `Entity`.
- `parent` refers to another `id` in the same file and is omitted for roots.
- `components` holds built-in components by registry name.
- `dynamic` holds components that a game module registered (see below). It is
  omitted from the file when empty, so scenes without module components look
  exactly as they did before the key existed.

The new-project template writes `scenes/main.scene`; the file name and extension
are a convention, not a requirement. `Scene::save`, `Scene::load` and
`Scene::load_from(&dyn AssetSource, path)` take any path.

## Why component values are inline

Built-in component values are stored as `ron::value::RawValue`, which keeps the
RON text verbatim and writes it inline. `ron::Value` would lose the struct
syntax, and strings would give quoted, escaped text. The scene format therefore
does not need to know any component type: the file is a list of names and opaque
values, and the type registry interprets them when the scene is loaded.

## The `dynamic:` key

`dynamic` maps a component name to a map from field name to value. The names and
fields come from the module's `Description` (see [abi.md](abi.md)); the runtime
registers them as dynamic types before the scene is loaded.

Value types follow the ABI field types:

| Field type | RON/JSON value |
|---|---|
| `f32` | a finite number |
| `i32` | an integer in the `i32` range |
| `u32` | a non-negative integer in the `u32` range |
| `bool` | `true` or `false` |
| `f32xN`, `i32xN`, `u32xN` (N from 1 to 16) | a list of exactly N numbers of that type |

Rules, as enforced by `ymer-scene/src/dynamic.rs` and covered by
`crates/ymer-scene/tests/dynamic.rs`:

- Missing fields take the value from the component's default. An empty map
  (`"Health": {}`) gives the full default.
- An unknown field is an error naming the component and the field.
- A value of the wrong type, an out-of-range integer, or an array of the wrong
  length is an error naming the component and the field.
- A dynamic component name that no module registered is an error
  (`scene uses dynamic component '...' that no module has registered`). This
  differs from built-in components, where an unknown name in `components` only
  logs a warning and is skipped.
- A dynamic type must not share a name with a built-in type. Its default must
  contain every field.
- Several dynamic components can sit on one entity. The runtime stores them in a
  single ECS component, `DynamicComponent`, a map from component name to field
  values (bevy allows only one component per Rust type on an entity). Each name
  in it also has an empty marker component (`ymer::module::<Name>`, E-33), so
  entities fall into bevy archetypes by their module components and module
  queries visit only the archetypes that match. Hooks and the registry keep the
  markers in step; code that adds or removes a name in place through `get_mut`
  calls `ymer_scene::sync_module_markers` afterwards.
- Saving writes fields in schema order and round-trips: loading a saved scene
  and saving it again gives the same text.

`examples/sandbox/scenes/main.scene` is a complete example.

## Asset names

```ron
(mesh:"builtin/cube",texture:"textures/brick.png",color:(r:1.0,g:1.0,b:1.0,a:1.0))
```

Names, never indices. `builtin/cube` and `builtin/plane` always exist. Textures
are named by their path relative to the asset root (project root or archive
root). See [assets.md](assets.md).

## What is not saved

- `GlobalTransform`: derived data, recomputed after loading.
- Anything the registry does not know, including resources.
- `SpriteAnimation::timer`: runtime state.

## Prefabs

The same format. `Scene::from_subtree` writes one entity with all its children;
the root gets `id: 0`, and parent links that point outside the selection are
dropped. A prefab is a copy with no link back to the file.

## Loading and saving in code

```rust
let scene = Scene::from_world(&mut world, &registry);
scene.save("scenes/main.scene")?;

clear_scene(&mut world, &registry);
Scene::load("scenes/main.scene")?.spawn_into(&mut world, &registry)?;

let prefab = Scene::from_subtree(&mut world, &registry, entity);
```

Use `clear_scene`, not `World::clear_entities()`; the latter deletes the
resources too, because bevy_ecs 0.19 stores them as components.

`GameRuntime` loads the start scene at startup. Switching scene at runtime and
saving a generated scene from a module are planned; no host import for either
exists in `abi.md`.
