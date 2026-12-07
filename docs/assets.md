# Assets

## Asset source

All file access goes through the `AssetSource` trait in `ymer-core`: `read`,
`list(prefix, extension)`, `exists`, `read_to_string`. Paths are relative to the
asset root and always use `/`. There are two implementations in `ymer-pak`:

- `LooseFiles`: a directory on disk. The runner uses it for a directory that
  contains `game.ron`.
- `PakArchive`: a `.pak` archive, which is what an exported game uses.

Both go through the same code, so there is one path to test and no bugs that only
appear in exported games.

## Textures

Every `.png` in the asset source is loaded by the runner at startup and named by
its path, for example `textures/brick.png`. That string is what `MeshInstance`
and `Sprite` store in scene files. A texture that fails to decode logs a warning
and is skipped.

## glTF models

Every `.glb` in the asset source is imported by the runner at startup
(`.glb` only: a `.gltf` that refers to external files cannot be resolved from an
archive). Each mesh is registered as `"{path}#{mesh name}"`, for example
`"models/robot.glb#Body"`. If the mesh's material has a `baseColorTexture`, the
texture is registered as `"{path}#tex{image index}"`. A scene uses these names in
`MeshInstance`.

Mesh and texture handles are runtime data, which is why this is redone on every
start; the names in the scene files are what persists.

Materials: only `pbrMetallicRoughness.baseColorTexture` and `.baseColorFactor`
are read. With a texture, `baseColorFactor` still becomes `MeshInstance.color`
and tints the texture. Without a texture, `baseColorFactor` is the whole colour.
A mesh with several primitives that use different materials gets only the first
primitive's material, because `MeshInstance` has one texture and one colour.

Not imported: metallic/roughness, normal, emissive and occlusion textures;
animations and skeletons; cameras and lights in the file; more than one scene
per file (only `defaultScene`, or the first).

The import returns the node tree as plain data (`GltfAsset`: names, transforms,
mesh and texture names, children), with no knowledge of `Scene`, which keeps
`ymer-render` independent of the scene format. Turning a model into a prefab is
editor work; a GUI import is planned, and nothing in the CLI does it today.

## What export includes

`ymer export` packs `game.ron`, the game module, and everything under the
project's scenes, textures and prefabs directories (the names come from
`project.ymer`; defaults `scenes`, `textures`, `prefabs`). Put models and other
assets in one of those directories, otherwise they are not in `game.pak`.
`project.ymer` is never included.

## The `.pak` format

```text
header    "JPAK" | format_version u32 | entry_count u32 | index_offset u64
data      the contents of all files, in sorted order
index     per file: path, offset, sizes, compression, crc32
```

- Files can be read individually without unpacking the archive.
- zstd is applied per file and only when it saves enough (PNG, JPEG, WebP, Ogg
  and MP3 are never recompressed).
- Sorted order: the same input gives the same archive, byte for byte.
- A crc32 per file turns a damaged file into a readable error.
- `FORMAT_VERSION` is 1. It is raised only for breaking changes, and a newer
  runner should read older archives.
