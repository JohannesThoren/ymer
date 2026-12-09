# Mods

Mods in Ymer 2.0 are **data packs** that may also carry **code**: a mod changes
data, scenes and assets, and can ship its own wasm module with components and
systems (see "Mods with code" below). A mod never replaces the game module.
What the files mean (monsters, rooms, images) is up to the game, not Ymer.

## Status

Mod loading is implemented in the native runner (`ymer-runner`), including mod
modules (`GameRuntime::load_with_mods`). On the web target modules do not run, so
mods are not loaded there. `abi.md` has no host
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
- **Turning mods off (E-17):** the game module can list the mods, compare their digest
  with another player and turn a mod on or off for the next start (`mods_list`,
  `mods_digest`, `mods_set_enabled` in `abi.md`, "Mods"). The runner stores the choice in
  `saves/<game name>.mods.json` and skips turned-off mods at start (they are still listed).
- **Protected files:** `game.ron` and the game module (`module` in `game.ron`)
  can never be shadowed. A mod that contains them still loads, but those files
  are ignored with a warning. A mod adds code only through its own `module`
  (below), never by replacing the game's.

## Mods with code

A mod may ship a module with the same ABI as the game module (`abi.md`):
`mod.json` has `"module": "<path of a wasm file in the mod>"`. Without it the
mod is data only and works as before.

**Loading.** `GameRuntime::load` loads the game module. After the runner has
applied the mods it calls `GameRuntime::load_mods(&packs)`, which loads each mod
module in mod-id order. Every module runs in **its own sandbox instance** (own
memory, own fuel and memory limits per call). The module file is read from the
mod's own files only, so no other mod can shadow it, and its bytes are part of
the mod digest (`ModPack::digest` covers every file). `load_mods` returns one
`ModLoadReport { id, state }` per mod that has a module; `mod_status()` returns
the current states (`Loaded`, or `Disabled(reason)`).

**Namespacing.** The mod module keeps writing plain names in its Description
(`Bob`). The host registers them as `<mod-id>/<Name>` (`wobble/Bob`). That is
the name in scenes (`dynamic: {"wobble/Bob": {...}}`), in `save_scene` and in
the editor. Mod ids are `[a-z0-9_-]+`, and component names of any module may not
contain `/` or `:` (`:` only in the `game:` prefix below), so a mod component can
never collide with a game component or with another mod's.

**Visibility.** A mod system may read and write its own components, the engine
components (`Transform`, `Sprite`) and the game components that the game module
marks `"public": true` in its Description (default false). A mod names such a
component as `game:<Name>`: it declares it in its own `components` with the exact
schema (fields and types) and uses the same name in `reads`/`writes`. At load
the host checks that the game has that component, that it is public and that the
schema is identical; otherwise the mod is disabled with an error naming the mod
and the component. Mod components are never visible to the game module or to
other mods (the game module does not run mod components, scenes can still hold
them).

**Order per frame.** The game module's systems (in id order, as declared), then
each mod module in mod-id order, each in system-id order, then the game's
`ymer_ui`. Every system sees the effects of the earlier ones.

**Failure.** A mod module that fails to load (bad wasm, wrong ABI, bad
Description, a forbidden `game:` reference), traps, runs out of fuel or returns a
bad blob is **disabled**: the error is logged with the mod id, stored in
`mod_status()`, and the module never runs again. The frame it failed in leaves
the world untouched for that system. The game and the other mods keep running.
The game module's own failure still makes `step` return the error. A disabled
mod's components stay registered, so scenes that hold them still load (they are
inert data).

**Storage.** `storage_*` keys written by a mod module are prefixed with
`mod.<id>.` so a mod cannot overwrite the game's saves.

**Out of scope:** a mod module's `ymer_ui` export is ignored. Mods cannot yet
add UI from code.

## `ModPack`

A directory or archive with a `mod.json` and any files:

```json
{ "id": "demo", "version": "1.0.0", "api": 1, "name": "Demo",
  "game": "My Game", "ymer": "0.1.0", "module": "code/demo.wasm" }
```

- `id`: lowercase `a-z`, `0-9`, `_` and `-`. `api`: at least 1.
- `game` (optional): must equal `name` in the game's `game.ron`, otherwise the
  mod is rejected. Without it the mod fits every game.
- `ymer` (optional): the lowest engine version, `1`, `1.2` or `1.2.3` (a `-pre`
  or `+build` suffix is ignored). The engine version (`CARGO_PKG_VERSION`) must be
  at least this; a too-new mod is rejected. An unparsable value is a bad
  manifest. `ModPack::check_compat(game, engine_version)` does both checks.
- `module` (optional): path of a wasm file inside the mod; see "Mods with code".
  A path that is not in the mod is a bad manifest.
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
