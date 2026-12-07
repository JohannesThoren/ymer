# Mods

Mods in Ymer 2.0 are **data packs**. A mod changes data, scenes and assets; it
does not replace or extend the game module. What the files mean (monsters,
rooms, images) is up to the game, not Ymer.

## Status

Mod loading is implemented in the native runner (`ymer-runner`). On the web
target modules do not run, so mods are not loaded there. `abi.md` has no host
import for a module to read mod files; a module sees mod files only through the
same file functions it uses for the game's own files.

## Layout and layering

```text
my-game/
  my-game[.exe]       the runner
  game.pak
  mods/               optional
    nice-weapons.pak          a .pak with mod.json at its root
    other-mod/mod.json        or a folder with mod.json (for development)
```

- The runner reads `mods/` next to the executable, in file-name order, and logs
  every mod it loads (id, version, hash). `--no-mods` skips the directory.
  Files other than `*.pak` and folders are ignored.
- A mod is skipped, with an error in the log and without stopping the game, if
  it cannot be read (corrupt `.pak`, bad `mod.json`), is for another game or a
  newer engine, or repeats the `id` of a mod that was already loaded.
- Mods are layered over the game's files (`OverlayAssets`, `ymer_runtime::mods`):
  a path the game reads comes from a mod if one has it, otherwise from the game.
  `list` merges the names. When two mods have the same path, the mod whose `id`
  sorts last wins, so the order never depends on the file system.
- `mod.json` itself is metadata and is not visible as a game file.
- **Protected files:** `game.ron` and the game module (`module` in `game.ron`)
  can never be shadowed. A mod that contains them still loads, but those files
  are ignored with a warning. Mods change data, scenes and assets, not code.

## `ModPack`

A directory or archive with a `mod.json` and any files:

```json
{ "id": "demo", "version": "1.0.0", "api": 1, "name": "Demo",
  "game": "My Game", "ymer": "0.1.0" }
```

- `id`: lowercase `a-z`, `0-9`, `_` and `-`. `api`: at least 1.
- `game` (optional): must equal `name` in the game's `game.ron`, otherwise the
  mod is rejected. Without it the mod fits every game.
- `ymer` (optional): the lowest engine version, `1`, `1.2` or `1.2.3` (a `-pre`
  or `+build` suffix is ignored). The engine version (`CARGO_PKG_VERSION`) must be
  at least this; a too-new mod is rejected. An unparsable value is a bad
  manifest. `ModPack::check_compat(game, engine_version)` does both checks.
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
