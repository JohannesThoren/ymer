# Ymer documentation

Ymer 2.0: one runtime loads any game; a game is a Rust module compiled to
`wasm32` plus data. See the [README](../README.md) for the overview.

| | |
|---|---|
| [Getting started](getting-started.md) | Create a project, write a module, build, run, export |
| [Architecture](architecture.md) | Runtime, module, editor and the boundaries between them |
| [Module ABI](abi.md) | The binary contract between runtime and module (v1, draft) |
| [Editor](editor.md) | `project.ymer`, the `ymer` CLI and export (the windowed GUI is planned) |
| [Scene format](scene-format.md) | RON scenes, prefabs, the `dynamic:` key |
| [Components](components.md) | Built-in components, resources, module components |
| [UI files](ui-format.md) | `.ui` screens in RON: nodes, images, nine-slices, anchors, limits |
| [Assets](assets.md) | Textures, glTF models, asset names, `.pak` |
| [Mods](mods.md) | Mods as data packs |
| [Building and testing](building.md) | Commands, targets, tests |
| [Ymer 2.0 plan](ymer-2-plan.md) | Design decisions and phases (Swedish) |
