# Askr på Nintendo 3DS: plan

Utkast 2026-12-19 (Claude, med Johannes). Förutsättning: Askr-porten till Ymer 2 (E1–E9) och
E-34/E-35 i `ymer-2-plan.md`. Målmaskin: Johannes egen gamla (inte New) 3DS, filmad med mobil;
Citra/Azahar används bara för snabb felsökning, aldrig för tidsmätning.

## Läget i dag

- `3ds/` är en egen workspace med demon `ymer-3ds` (citro3d-backend, 578 rader, ljus per vertex i
  PICA-shadern, texturer i tvåpotenser 8–1024). Den kör en provscen, inte `GameRuntime`.
- `GameRuntime` kör moduler med `wasmtime`. 3DS har ingen JIT; `wasmtime`-tolken Pulley och `wasmi`
  är kandidater. Ingen är mätt på ARM11.
- Gamla 3DS: ARM11 268 MHz (en kärna för spelet), ca 64 MB appminne, ca 6 MB texturminne i
  praktiken, övre skärmen 400×240, undre 320×240, inget ljus i fragment-steget.

## Största risken: hastigheten

Askr kostar ca 1 ms per bildruta på en snabb PC i release (E4b+HUD: 1,4–2 ms). En tolk på 268 MHz
ligger typiskt 100–300 gånger långsammare än en PC-JIT: det kan bli 100+ ms, alltså under 10 bilder
per sekund. Planen börjar därför med en mätning, inte med portning.

## Faser

| Fas | Innehåll | Utgång | Tid |
|---|---|---|---|
| P0 Mätning | Bygg `wasmi` (och Pulley) för `armv6k-nintendo-3ds`. Kör Askrs `askr_module.wasm` headless på en riktig 3DS: ett `step` i rum med 2 500 entiteter, mät ms. Ta även en syntetisk tolkmätning (fib, minnesloop) för jämförelse med PC. | Siffror på riktig hårdvara, valt wasm-läge, budget: max entiteter, steg per sekund. Beslutspunkt: går Askr oförändrat, eller krävs lägre entitetstal / 30 Hz / färre system? | 8 h + hårdvarutid |
| P1 Runtime utan wasmtime | `ymer-runtime` delas i `GameRuntime` (plattformsoberoende) och en `WasmEngine`-trait; `wasmtime` och `wasmi` som funktioner. `ymer-core` med `guest`-ABI orört. Bygger för 3DS (std via `-Z build-std`). | `GameRuntime` startar `askr_module.wasm` i `ymer-3ds` | 14 h |
| P2 Plattformslager | Indata (HID: knappar, cirkelplatta, tryckskärm som pekare E-14), lagring på SD-kortet (`storage`), tid, `platform() = "3ds"`, nätverk: `net_*`/`http_*` över `soc` (E-11/E-12); HTTPS mot kontoservern kräver TLS på 3DS (se beslut 3). | Alla `GameRuntime`-anrop har en 3DS-implementation eller ett tydligt `unsupported` | 14 h |
| P3 Rendering | `RenderList` → `Citro3dBackend`: sprites som quads (unlit, E-32), UI-lista, scissor för letterbox (E-34), två skärmar (`Ui.screen`, E-35), textatlas för text. Sprite-batching: en draw per textur. Texturbudget 6 MB: atlaser i tvåpotenser. | Askrs provrum ritas på övre skärmen, väska/meny på undre | 20 h |
| P4 Grafik G4 | 20 px per ruta i `assets/platform/3ds/art/` (E-35): nedskalad ur 64 px och efterputsad för hand; UI-bilder halverade (slots ca 24 px, ikoner 16 px, text 10 pt). Vy 20 × 12 rutor (400×240, 20 px), nästan PC:ns 20 × 11,25. Färgdjup: RGBA5551/RGB565 där alfa inte behövs (halverar minnet). | Bildark i provrum, texturminne under budget | 12 h |
| P5 Prestanda | Mät med P0:s budget: entitetstak per rum (strömma färre rum), 30 Hz-steg, färre per-bildruta-frågor (E-33 finns), egen HUD-lätt-variant. | Spelbar bildfrekvens (mål 30 fps) på riktig 3DS | 12 h |
| P6 Paketering | `.3dsx` (och `.cia` senare), `game.pak` i `romfs` eller på SD, ikon/banner. `cargo 3ds`-bygge i CI-liknande skript. | En fil att lägga på SD-kortet | 6 h |
| P7 Hårdvarutest | Johannes filmar; checklista: start, rum, strid, väska, handlare, spara, ladda, konto (om nät). | Rapport med fynd | 8 h |

Summa ca 95 h plus hårdvarutid.

## Beslut som behövs (förslag inom parentes)

1. **Spelvy (beslutat 2026-12-19): 20 px per ruta, 20 × 12 rutor.** Risk: figurerna blir små (ca 20 px); avgörs av test på konsolen, fallback 24 px.
2. **Wasm-motor:** avgörs av P0; `wasmi` är förstahandsval, Pulley andra.
3. **Konto på 3DS:** 3DS-TLS är begränsat. Förslag: konto och synk går via en liten HTTP-brygga
   (servern accepterar `http` på lokalt nät/bakom proxy) eller så är 3DS-versionen först offline med
   lokal sparfil. Flerspelare (E7) på 3DS är utanför första versionen.
4. **Ljud:** inget i 2.0; 3DS likadant.
5. **Gamla 3DS som mål, New 3DS som bonus** (förslag).

## Ej mål för första 3DS-versionen

Flerspelare, mods med kod, kontoserver över HTTPS, 3D-effekten (stereoskopi), ljud.
