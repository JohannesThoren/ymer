# Mods

Ymer har tre delar för mods. Själva spelet bestämmer vad en mod får göra; Ymer bestämmer
hur den laddas, körs och jämförs.

## `ScriptHost` (crate `ymer-mod`)

Ett litet gränssnitt som inte beror på någon skriptmotor och bygger för `wasm32`:

```rust
pub trait ScriptHost {
    fn load(&mut self, name: &str, source: &str) -> Result<(), ScriptError>;
    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError>;
}
```

- `load` tar TypeScript eller JavaScript. Misslyckas det ska tidigare skript ligga kvar.
- `call` tar och ger JSON som text. En funktion som returnerar `undefined` ger `"null"`.
- `Limits { fuel, memory_bytes }` anger tid och minne per anrop respektive instans.
- `ScriptError`: `Load`, `NoSuchFunction`, `Runtime`, `Timeout`, `OutOfMemory`, `InvalidJson`.

## Backends

- **Native:** `ymer_script::ModHost` (QuickJS i wasmtime, bränsle och minnesgräns).
- **Webb:** `ymer_mod_web::WebModHost` (webbläsarens JS-motor; bara wasm32). Samma trait,
  samma `ScriptError` för samma fel, TypeScript strippas med `ymer-ts`. **Skillnader mot
  native:** ingen bränsle-, minnes- eller tidsgräns (`Limits` används inte), eftersom
  `ScriptHost::call` är synkron och huvudtråden inte kan vänta på en Worker; ett skript som
  hänger fryser fliken. Isoleringen är bästa möjliga (`fetch`, `document`, `window`,
  `globalThis`, `eval`, `Function` m.fl. skuggas) och ingen säkerhetsgräns. Kräver att sidan
  tillåter `new Function`. En Worker med avbrott kräver ett asynkront `ScriptHost` och är
  framtida arbete. Testas i Node: `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner
  cargo test -p ymer-mod-web --target wasm32-unknown-unknown --test web` (kör **utan** `-q`).

## `ModPack`

En mapp med filer och en `mod.json`:

```json
{ "id": "demo", "version": "1.0.0", "api": 1, "name": "Demo" }
```

- `id`: a–z (små bokstäver), 0–9, `_` och `-`. `api`: minst 1.
- `ModPack::from_files` (alla plattformar) och `ModPack::from_dir` (inte wasm32).
- **`.pak` är formatet mods levereras i.** `from_pak_bytes` (alla plattformar, t.ex. en
  uppladdad fil i webbläsaren), `from_pak_file` (inte wasm32), `to_pak_bytes` och
  `to_pak_file`. Samma innehåll ger samma bytes, och `hash()` är densamma för mapp och
  `.pak`. Arkivet kontrolleras (poster utanför filen, orimliga storlekar och zstd-bomber
  ger fel) och sedan gäller samma regler som för en mapp. Funktionen är feature `pak`
  (på som standard); utan den har `ymer-mod` inga beroenden utöver serde.
- Sökvägar måste vara relativa, med `/`, utan `..`, `.`, tomma delar, `\` eller `:`.
  Dubbletter och symboliska länkar avvisas.
- `digest()` är SHA-256 över sorterade (sökväg, längd, innehåll); `hash()` är dess första
  åtta byte som tal. Använd `digest()` när någon ska lita på att två spelare har samma mod;
  `hash()` är bara kort att skicka och visa. Mapp och `.pak` med samma filer ger samma värden.
- `from_dir` hoppar över filer och mappar som börjar med `.` samt `Thumbs.db` och
  `desktop.ini`, så att samma mod får samma hash på alla datorer.
- `files_with_ext("ts")` ger filerna med en viss ändelse.

Vad filerna betyder (monster, rum, skript) bestäms av spelet, inte av Ymer.
