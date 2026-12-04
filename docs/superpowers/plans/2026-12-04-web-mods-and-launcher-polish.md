# Web mods menu + launcher polish — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Finish the Ymer launcher: on the web the player can add `.pak` mods from a file picker, they persist in IndexedDB, and Askr installs the enabled ones on Play; plus the two open launcher polish items.

**Architecture:** Everything player-facing stays in `ymer-runtime::launcher` (ymer-ui). Pure logic (pak → `ModEntry`, add/remove, enabled-set bookkeeping, a `ModStore` trait with an in-memory impl) is target-independent and tested natively. The browser-only parts (`IndexedDbStore`, file picker, polling inbox) live behind `cfg(target_arch = "wasm32")` and talk to the sync UI through a shared inbox the `App` drains each frame. Askr gets one install path, `install_packs`, used by native (folder scan) and web (stored bytes).

**Tech Stack:** Rust 2024, ymer-ui, ymer-runtime, ymer-mod (`ModPack`), web-sys (IndexedDB, File, Blob, HtmlInputElement), wasm-bindgen-futures, wasm-bindgen-test (Node), Askr `askr-game`.

**Spec:** the launcher design approved by the user on 2026-12-04 (conversation: Play / Settings / Mods / Quit; mods menu only if the game enables mods; web mods persisted in IndexedDB). Built so far: L1 `e0f05f5`, L2 `095fedc`/`6397f2d`, L3 Ymer `3268d86` + Askr `e305b06` (all local, not pushed).

## Global Constraints

- Do not push to GitHub or merge to a shared branch unless the user says so.
- Commits end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_01GDxZ9HvNVKfHzg1VePaDcC`.
- UI is `ymer-ui` only; no other UI crate. UI strings are Swedish.
- Anything general for the engine goes in Ymer, not Askr.
- Disk is tight: `export CARGO_INCREMENTAL=0`; run Askr test files one at a time (`cargo test -q -p askr-game --test <name>`) and `cargo clean -p askr-game` between them when under ~5 GB free; free space only by deleting my own enumerated caches (`target/debug/incremental`, `target/wasm32-unknown-unknown`, `target/release`; `cargo clean -p askr-game -p askr-account -p askr-relay -p askr-protocol`); ask before deleting anything else.
- No headless browser / Playwright screenshots (denied earlier; do not work around).
- Test summaries must count `FAILED` and `^error`, not only `test result` lines.
- wasm checks: `cargo check -p ymer-runtime --target wasm32-unknown-unknown --no-default-features`; `cargo check -p askr-game --target wasm32-unknown-unknown`.
- A mod's id in the launcher is its file name (`zoo.pak`); web mods use the uploaded file name.

## Review Focus

1. Adding the same file name twice (or two files with the same manifest id): must replace/refuse with a visible message, never silently double-install or crash `ModStack::with` into vanilla.
2. The player cancels the file picker: no event ever fires; the menu must not get stuck "waiting".
3. IndexedDB unavailable or write fails (private mode, quota): mods still work for the session and the menu says they won't be remembered.
4. Removing a mod that is enabled: it leaves the list, `settings.enabled_mods`, and storage; a stale id in saved settings for a mod that no longer exists is ignored, not an error.
5. A pak that is huge, empty, or not a pak: listed with its error (never enabled), no panic, bounded memory.

---

### Task 1: Launcher polish — checkbox contrast and a scrolling mods list

**Files:**
- Modify: `crates/ymer-ui/src/draw.rs` (checkbox/radio box colors), `crates/ymer-runtime/src/launcher.rs` (`mods_screen`)
- Test: `crates/ymer-ui/tests/widgets.rs`, `crates/ymer-runtime/tests/launcher.rs`

**Interfaces:**
- Consumes: `Node::scroll(id)`, `Command::Rect` list from `draw()`.
- Produces: nothing new publicly; mods list body is inside a `scroll("mods.list")` node.

- [ ] **Step 1: Write failing tests.** `unchecked_checkbox_box_contrasts_with_the_panel_behind_it` in `widgets.rs`: draw a checkbox on a `CARD`-colored panel; assert the box rect's color differs from the panel color by at least 0.12 in luminance (compute with `0.2126r+0.7152g+0.0722b`). `a_long_mods_list_is_scrollable` in `launcher.rs`: 30 entries, Mods screen, `doc.find("mods.list")` is `Kind::Scroll` and the Back button (`launcher.back`) is not inside it (it stays visible).
- [ ] **Step 2: Run** `cargo test -q -p ymer-ui --test widgets` and `-p ymer-runtime --test launcher`. Expected: both new tests FAIL.
- [ ] **Step 3: Implement.** Checkbox/radio unchecked box uses a lighter border-style fill (e.g. `shade(parent_bg_or_default, 1.6)`) with a 1 px lighter outline rect; `mods_screen` wraps the entry nodes in `Node::scroll("mods.list")` with `Size::Fill` width and `Size::Fixed(260.0)` max-ish height.
- [ ] **Step 4: Run** the same commands plus `cargo run -q -p ymer-runtime --example launcher_shots -- /home/claude/shots` and read `launcher-4-mods.png`. Expected: PASS and visibly distinct boxes.
- [ ] **Step 5: Commit** `ymer-ui: visible checkbox boxes; launcher mods list scrolls`.

### Task 2: Pure web-mods model in the launcher (add/remove, store trait)

**Files:**
- Create: `crates/ymer-runtime/src/mod_store.rs`
- Modify: `crates/ymer-runtime/src/launcher.rs`, `crates/ymer-runtime/src/lib.rs` (`pub mod mod_store;`)
- Test: `crates/ymer-runtime/tests/mod_store.rs`, `crates/ymer-runtime/tests/launcher.rs`

**Interfaces:**
- Produces (used by Tasks 3–4):
  - `pub trait ModStore { fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String>; fn remove(&mut self, name: &str) -> Result<(), String>; fn all(&self) -> Vec<(String, Vec<u8>)>; }`
  - `pub struct MemoryStore` implementing it (insertion-ordered, `put` replaces same name).
  - `ModEntry::from_pak(name: &str, bytes: &[u8]) -> ModEntry` (parses with `ymer_mod::ModPack::from_pak_bytes`; error entry on failure or empty input; same display format as `scan_dir`).
  - `ModSupport { entries, can_add: bool }` (new field, `Default` false) and `ModSupport::upsert(&mut self, entry: ModEntry)` (replace by id, keep order sorted by id) / `remove(&mut self, id: &str) -> bool`.
  - `Requests { add_mod: bool, remove_mod: Option<String>, .. }` (new fields; `Requests` loses `Copy` only if needed — keep `Clone`).
  - Launcher ids: `mods.add` button (only when `can_add`), `mods.remove:{id}` button per entry (only when `can_add`).
  - `LauncherState::notice: Option<String>` shown on the Mods screen (muted line).

- [ ] **Step 1: Write failing tests.**
  `memory_store_put_replaces_same_name_and_keeps_order`; `entry_from_pak_reads_name_version_and_flags_garbage_and_empty_input` (valid pak built with `ModPack::from_files`, `b"x"`, `&[]`); `upsert_replaces_by_id_and_stays_sorted`; `remove_returns_whether_it_existed`; in launcher tests: `add_button_exists_only_when_the_game_can_add_mods` (`mods.add` present iff `can_add`), `clicking_add_sets_the_request` (`requests.add_mod`), `clicking_remove_sets_remove_mod_and_the_request_is_taken_by_the_app`, `removing_an_enabled_mod_also_drops_it_from_settings_enabled_mods` (via a new `LauncherState::remove_mod(&mut self, id)` that updates entries, `settings.enabled_mods`, and sets `requests.save`), `stale_ids_in_saved_enabled_mods_are_ignored` (settings lists `gone.pak`; `enabled_mods()` does not contain it).
- [ ] **Step 2: Run** `cargo test -q -p ymer-runtime --test mod_store --test launcher`. Expected: compile errors / FAIL for each new item.
- [ ] **Step 3: Implement** the signatures above. `LauncherState::enabled_mods()` already filters to existing entries; keep it that way. Messages (Swedish): `"{name} ersatte en tidigare fil med samma namn."` for a replace, `"{name} kan inte läsas: {error}"` for a bad pak.
- [ ] **Step 4: Run** the command from Step 2 plus `cargo clippy -q -p ymer-runtime --all-targets -- -D warnings`. Expected: all pass, no warnings.
- [ ] **Step 5: Commit** `launcher: add/remove mods model and ModStore trait`.

### Task 3: Browser plumbing — IndexedDB store, file picker, inbox (wasm32)

**Files:**
- Create: `crates/ymer-runtime/src/web_mods.rs` (`#[cfg(target_arch = "wasm32")]`), `crates/ymer-runtime/tests/web.rs` (`wasm_bindgen_test`, Node-compatible parts only)
- Modify: `crates/ymer-runtime/src/lib.rs` (`App::with_mod_store`, per-frame inbox drain, handle `requests.add_mod`/`remove_mod`), `Cargo.toml` (workspace `web-sys` features: `"IdbFactory","IdbOpenDbRequest","IdbDatabase","IdbTransaction","IdbObjectStore","IdbRequest","IdbVersionChangeEvent","File","FileList","Blob","HtmlInputElement","Event","EventTarget","DomException"`)

**Interfaces:**
- Consumes: `ModStore` (Task 2), `LauncherState.requests`, `ModEntry::from_pak`.
- Produces:
  - `pub struct WebInbox` (thread_local `Rc<RefCell<Vec<WebModEvent>>>`) and `pub enum WebModEvent { Restored(Vec<(String, Vec<u8>)>), Picked(Vec<(String, Vec<u8>)>), StoreFailed(String), Unavailable(String) }`.
  - `pub fn pick_pak_files(inbox: WebInbox)` — creates a hidden `<input type="file" accept=".pak" multiple>`, clicks it, on `change` reads each file via `File::array_buffer()` and pushes `Picked`; no event on cancel; removes the element afterwards.
  - `pub struct IndexedDbStore` implementing writes through a fire-and-forget async task (`spawn_local`) that pushes `StoreFailed(msg)` on error; `IndexedDbStore::restore(inbox)` reads all entries on start and pushes `Restored`. DB `ymer-mods`, store `paks`, key = file name, value = `Uint8Array`.
  - `App::with_mod_store(self, store: Box<dyn ModStore>) -> Self` (all targets; native tests use `MemoryStore`). On wasm the default is `IndexedDbStore`, falling back to `MemoryStore` plus `notice = "Mods sparas inte i den här webbläsaren (privat läge?)."` when IndexedDB is unavailable.
  - Pure helper (native-testable, in `launcher.rs`): `LauncherState::apply_web_event(&mut self, ev: WebModEvent-like)` — define the event enum in `mod_store.rs` (not wasm-gated) so this is testable natively.

- [ ] **Step 1: Write failing tests (native, in `tests/launcher.rs`).** `restored_mods_fill_the_list_and_apply_saved_choices`; `a_picked_mod_is_listed_stored_and_starts_disabled`; `a_picked_duplicate_name_replaces_the_entry_and_sets_a_notice`; `store_failure_sets_the_not_remembered_notice_but_keeps_the_mod`; `a_bad_pak_is_listed_with_its_error`. Wasm test in `tests/web.rs`: `inbox_collects_events_in_order` (pure `WebInbox` push/drain, runs in Node).
- [ ] **Step 2: Run** `cargo test -q -p ymer-runtime --test launcher` (FAIL) and `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner cargo test -p ymer-runtime --target wasm32-unknown-unknown --no-default-features --test web` (FAIL; no `-q`).
- [ ] **Step 3: Implement** the event enum + `apply_web_event` first (native tests green), then `web_mods.rs` and the `App` drain/dispatch, mirroring `process_launcher`: after `Picked`/`Restored` call `apply_web_event`, then `store.put` for picked files; for `requests.remove_mod` call `store.remove` and `LauncherState::remove_mod`.
- [ ] **Step 4: Run** Step 2 commands (expect PASS), then `cargo check -p ymer-runtime --target wasm32-unknown-unknown --no-default-features` and clippy for both targets. IndexedDB and the picker themselves are **not** exercised by any test here (Node has neither); say so in the commit body.
- [ ] **Step 5: Commit** `ymer-runtime: web mod store (IndexedDB), file picker and event inbox`.

### Task 4: Askr web path — one install path for folder and stored bytes

**Files:**
- Modify: `game/src/mods.rs`, `game/src/app.rs`, `game/src/scripting.rs` (wire `Scripts::web()`), `README.md` ("Göra mods" section: web instructions)
- Test: `game/tests/modstack.rs`, `game/tests/web_mods.rs` (new, native)

**Interfaces:**
- Consumes: `LauncherState::enabled_mods()`, `ModEntry` ids, `Scripts::web()` (wasm), `ModStack::with(Vec<ModPack>)`.
- Produces:
  - `pub fn install_packs(world: &mut World, packs: Vec<ModPack>) -> Result<usize, String>` — vanilla + `packs`; installs `Scripts::native` on native or `Scripts::web()` on wasm if absent; empty `packs` → `Ok(0)` without touching the world. `install_dir_mods_enabled` becomes `load_mods_dir_enabled` + `install_packs`.
  - `pub struct WebModBytes(pub Vec<(String, Vec<u8>)>)` (`Resource`): the launcher's stored files by name; `setup_mods_from_web(world)` filters by `enabled_mods()`, parses with `ModPack::from_pak_bytes`, then `install_packs`; any error → `fall_back_to_vanilla` with `log::error!` (same rule as native).
  - `launcher_mods()` on wasm returns `Some(ModSupport { entries: vec![], can_add: true })`.

- [ ] **Step 1: Write failing tests.** `install_packs_installs_vanilla_plus_given_packs_and_empty_is_a_noop` (modstack.rs); `web_setup_installs_only_enabled_stored_paks` and `two_stored_paks_with_the_same_manifest_id_fall_back_to_vanilla_instead_of_crashing` and `a_garbage_stored_pak_falls_back_to_vanilla` (`web_mods.rs`, calling `setup_mods_from_web` natively with a `WebModBytes` resource and a `LauncherState`).
- [ ] **Step 2: Run** `cargo test -q -p askr-game --test modstack --test web_mods` one file at a time. Expected: FAIL (missing items).
- [ ] **Step 3: Implement** the signatures above; on wasm `setup_mods` calls `setup_mods_from_web`. `App` side: when the user presses Play on web, copy the launcher's stored bytes into `WebModBytes` before the game's `setup` runs (Task 3's `App` owns the store; add `App::stored_mods()` accessor used by a small hook in `process_launcher` before `setup`).
- [ ] **Step 4: Run** all Askr test files one at a time (`for t in $(ls game/tests/*.rs | xargs -n1 basename | sed 's/\.rs//'); do ...; cargo clean -q -p askr-game; done`), `cargo clippy -q -p askr-game --all-targets -- -D warnings`, `cargo check -p askr-game --target wasm32-unknown-unknown`. Expected: 0 failed, clean.
- [ ] **Step 5: Commit** `askr: install_packs and the web mods path`.

### Task 5: Real-browser verification, docs, wrap-up

**Files:**
- Modify: `docs/bygga.md` (Ymer: launcher + web mods section), `README.md` (Askr)

- [ ] **Step 1: Build the web game:** `./game/build-web.sh` then `python3 -m http.server -d game 8080` (needs `wasm-bindgen-cli` matching `Cargo.lock`; the script says how to install). Expected: `game/pkg` exists.
- [ ] **Step 2: Manual check (user's own browser, or Claude in Chrome only if the user approves it):** open the page; Mods → "Lägg till mod…" → pick `examples/mods/slimes` built as a `.pak` (`cargo run -p askr-game --example pack_mod -- examples/mods/slimes /tmp/slimes.pak`); it appears, switch it on, Play, confirm slimes spawn; reload the page, confirm it is still listed and still on; remove it; reload, confirm it is gone; cancel the picker once and confirm the menu still works.
- [ ] **Step 3: Docs:** document the launcher (`App::with_launcher`, `LauncherConfig`, `ModSupport::scan_dir`, `can_add`, settings file/localStorage keys) and the web mod flow.
- [ ] **Step 4: Final whole-branch review** with one fresh reviewer on the most capable model over `3268d86^..HEAD` (Ymer) and `e305b06^..HEAD` (Askr), given the Review Focus above; one fix pass for Critical/Important (each RED→GREEN, suite green); minors listed as deferred.
- [ ] **Step 5: Commit docs.** Do **not** push; report and ask the user.

## Self-review

- Spec coverage: web mods menu, add/remove, IndexedDB persistence, enabled-only install on Play, polish items → Tasks 1–4; real-browser proof → Task 5.
- Types consistent: `ModEntry::from_pak`, `ModSupport.can_add`, `Requests.add_mod/remove_mod`, `LauncherState::remove_mod/apply_web_event`, `install_packs`, `WebModBytes` are named once in Interfaces and reused unchanged.
- Known gap, stated up front: no test environment here has IndexedDB or a file picker, so Task 3's browser code is verified only by compiling for wasm32 plus the manual check in Task 5 Step 2.
