# Module ABI v1

How the runtime (`GameRuntime`) talks to a game module: Rust compiled to
`wasm32-unknown-unknown`. The runtime owns the world; the module owns the rules.
All integers are little-endian. All pointers are offsets into the module's linear
memory (`u32`). Status: draft for 2.0, subject to change until `format` 1 is released.

## Module exports

| Export | Signature | Meaning |
|---|---|---|
| `memory` | memory | The module's linear memory. |
| `ymer_abi_version` | `() -> u32` | Must return `1`. The runtime refuses other values with a clear error. |
| `alloc` | `(len: u32) -> u32` | Allocate `len` bytes; the runtime writes input here. |
| `dealloc` | `(ptr: u32, len: u32)` | Free a block from `alloc` or a returned blob. |
| `ymer_describe` | `() -> u64` | Returns a packed blob `(ptr << 32) \| len` holding UTF-8 JSON, a `Description`. Called once at load. |
| `ymer_run_system` | `(system_id: u32, dt: f32, ptr: u32, len: u32) -> u64` | Runs one system. Input is a rows blob at `ptr/len`. Returns a packed output blob (see below). Called once per system per frame. |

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

Field types (fixed size, 4 bytes each unless an array): `f32`, `i32`, `u32`,
`bool` (stored as `u32` 0/1), and `[f32; N]`, `[i32; N]`, `[u32; N]` with `N` from 1 to 16
written as `"f32x3"`, `"i32x2"` and so on. A component's binary layout is its fields in
declaration order with no padding. A component index is its position in `components`.
A system's component list is `reads` followed by any names in `writes` not already in
`reads`; that order is the column order in the rows blob.

## Rows blob (runtime to module)

```
u32 entity_count
repeat entity_count times:
    u32 entity_id            (runtime-assigned handle, opaque to the module)
    for each component in the system's column order:
        component bytes      (layout from its schema)
```

Only entities that have all the system's components are included.

## Output blob (module to runtime)

Packed `(ptr << 32) | len`; the runtime reads it, then calls `dealloc`.

```
rows: same size and order as the input rows blob; only components named in `writes` are applied
u32 command_count
repeat command_count times:
    u32 kind
    kind 1 (despawn): u32 entity_id
    kind 2 (spawn):   u32 component_count, then for each: u32 component_index, component bytes
```

The runtime applies row changes, then commands, after the call returns. Modules never
hold references into the world.

## Host imports (module `"ymer"`)

| Import | Signature | Meaning |
|---|---|---|
| `log` | `(level: u32, ptr: u32, len: u32)` | Level 0 error, 1 warn, 2 info, 3 debug. UTF-8 text. |

More imports (input, time, storage, network, mod files, UI) are added as new,
numbered ABI versions; a module only sees imports of the version it declares.
