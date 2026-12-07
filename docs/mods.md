# Mods

Mods in Ymer 2.0 are **data packs**. A mod changes data, scenes and assets; it
does not replace or extend the game module. What the files mean (monsters,
rooms, images) is up to the game, not Ymer.

## Status

The `ModPack` library (crate `ymer-mod`) exists and is tested. Loading mod packs
in the runtime is **planned**: `ymer-runner` does not load a `mods/` directory
yet, and `abi.md` has no host import for a module to read mod files. The layout
under "Intended layout" and the layering rule are design intentions from [ymer-2-plan.md](ymer-2-plan.md), not behaviour you can use yet.

## `ModPack`

A directory or archive with a `mod.json` and any files:

```json
{ "id": "demo", "version": "1.0.0", "api": 1, "name": "Demo" }
```

- `id`: lowercase `a-z`, `0-9`, `_` and `-`. `api`: at least 1.
- `ModPack::from_files` (all platforms) and `ModPack::from_dir` (not wasm32).
- `.pak` is the delivery format: `from_pak_bytes` (all platforms, for example an
  uploaded file in a browser), `from_pak_file` (not wasm32), `to_pak_bytes`,
  `to_pak_file`. The same content gives the same bytes, and `hash()` is the same
  for a directory and a `.pak`. The archive is checked (entries outside the file,
  absurd sizes and zstd bombs are errors) and then the same rules apply as for a
  directory. This is the `pak` feature (on by default).
- Paths must be relative, use `/`, and contain no `..`, `.`, empty parts, `\` or
  `:`. Duplicates and symbolic links are rejected.
- `digest()` is SHA-256 over sorted (path, length, content); `hash()` is its first
  eight bytes as a number. Use `digest()` when someone must be able to trust that
  two players have the same mod; `hash()` is only short to send and show.
- `from_dir` skips files and directories that start with `.`, plus `Thumbs.db`
  and `desktop.ini`, so the same mod gets the same hash on every computer.
- `files_with_ext("ron")` returns the files with a given extension.
- With the `art` feature (on by default), `load_art` reads `art/<name>.png` from
  packs as named RGBA images: the name is the path under `art/` without `.png`,
  sizes must be whole multiples of a cell size you pass in, at most 1024 px per
  side and 1024 images; later packs override earlier images of the same name.

## Intended layout (planned)

```text
my-game/
  my-game[.exe]       the runner
  game.pak
  mods/               optional; one .pak per mod
    nice-weapons.pak
```

Mods are layered on top of the game's files: a file the game reads through the
host's file functions comes from the mod if it has one, otherwise from the game.
Mods are platform independent because they are plain bytes. The plan also
suggests `mod.json` fields `game` and `ymer` (minimum version) so that a mod for
another game or a too-new engine is rejected clearly; that is a proposal, and
`ModManifest` does not have those fields today.
