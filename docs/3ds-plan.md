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

## Uppmätt på gamla 3DS (2026-12-21)

Källa: `sdmc:/ymer-testbed.txt` från testbänken `ymer-testbed.3dsx` (`3ds/src/bin/ymer-testbed.rs`,
fallen i `crates/ymer-probe`, bygge `72ddfa5`), körd av Johannes på hans gamla 3DS den
2026-12-20. Alla fall PASS. wasmi 2.0.6 med bränsle påslaget; "bränsle" räknas här som
wasm-instruktioner (wasmis kostnadsmodell, ungefär 1 per instruktion).

| Fall | Tid | Bränsle / takt | Heap-topp | Anmärkning |
|---|---|---|---|---|
| wasmi-fib (fib(24)) | 266,7 ms | 1,65 M = 6,19 M instr/s | 9 kB | Ren tolkning, mest anrop och aritmetik |
| wasmi-minnesloop (1 MiB skriv+summera) | 1 692,3 ms | 29,4 M = 17,35 M instr/s | 1 098 kB | Enkla load/store i loop |
| wasmi-värdanrop (100 000 st) | 267,6 ms | 1,30 M = 4,86 M instr/s | 9 kB | **373 671 värdanrop/s** (ca 2,7 µs per anrop) |
| askr: kompilera (eager) | 3 978,1 ms | – | 2 996 kB | `askr_module.wasm` 800 kB, 29 importer, 8 exporter |
| askr: kompilera (lazy) | 556,5 ms | – | 1 799 kB | 7× snabbare start än eager |
| askr: instansiera+describe | 4 090,2 ms | 4,14 M = 1,01 M instr/s | 5 353 kB | abi 1, describe 9 690 B, linjärt minne 1 216 kB; låg takt = kompilering under körning |
| pak: zstd (ren Rust, ruzstd) | 1,6 ms | – | 48 kB | 67 B → 10 800 B |
| pak: game.pak | 859,8 ms | – | 4 612 kB | 129 filer, 743 kB → 1 658 kB |
| mod: trasigt .pak | 0,1 ms | – | 3 kB | Avvisas korrekt |
| ecs: 2 500 entiteter (bevy_ecs, native) | 17,8 ms | – | 428 kB | 2 500 spawn + 2 frågor |
| ui: layout (3 noder) | 0,1 ms | – | 5 kB | – |

Ej uppmätt än på hårdvara: posterna "askr: 100 steg (lazy/eager)" (spelar upp en inspelning av
Askrs första 100 bildrutor på wasmi, bygge `28471bf`) och minnesfallen "minne: största block"
/ "minne: totalt ledigt" (P1 lägger till dem). Ingen Pulley-mätning.

### Budget (preliminär)

- **Askr-steget kostar ca 1,38 M wasm-instruktioner per bildruta** (wasmi-bränsle per steg,
  uppmätt på PC över Askrs första bildrutor; modulens del: alla system och UI, utan ECS-värd
  och rendering).
- Tolktakten på 3DS för den sortens kod ligger mellan värdanropsfallet (4,9 M instr/s) och
  fib (6,2 M instr/s); minnesloopen (17 M/s) är ett bästa fall som Askr inte liknar. Räkna
  med **ca 6 M instr/s**.
- Vid 30 Hz är budgeten 33 ms per bildruta, alltså **ca 0,2 M instr/bildruta** för hela
  modulen, och då är ECS, radbygge och rendering inte medräknade.
- 1,38 M / 0,2 M ≈ **7× över budget vid 30 Hz** (14× vid 60 Hz). Oförändrat blir Askr-steget
  ca 220–280 ms, alltså **ca 4 steg per sekund**.
- Start: lazy-kompilering (556 ms) i stället för eager (3,98 s). Instansiering + `describe`
  tar ändå ca 4 s, för funktionerna kompileras när de först anropas.
- Minne är inte flaskhalsen: högsta heap-topp hittills 5,4 MB (instansiering) och 4,6 MB
  (game.pak) av ca 64 MB appminne.

**Beslutspunkt (preliminär):** Askr går *inte* oförändrat på gamla 3DS. Det krävs ungefär en
sjundedel av dagens arbete per bildruta vid 30 Hz: färre system per bildruta, lägre
entitetstal per rum, E-33 (färre per-bildruta-frågor), en HUD-lätt variant och färre
värdanrop (2,7 µs styck). Beslutet blir slutligt när "askr: 100 steg" har körts på konsolen
och ger ms per steg direkt i stället för ur instruktionstakten.

### P0: stängt och öppet

| Punkt | Läge |
|---|---|
| Bygga `wasmi` för `armv6k-nintendo-3ds` | **Stängd.** Kör på hårdvara (testbänken). |
| Syntetisk tolkmätning (fib, minnesloop) | **Stängd** på 3DS, plus värdanrop. PC-kolumnen för jämförelse saknas (se nedan). |
| Askrs `askr_module.wasm` laddas och instansieras på 3DS | **Stängd.** Kompilering eager/lazy och instansiering+describe uppmätta. |
| Valt wasm-läge | **Preliminärt stängd:** `wasmi`, lat kompilering (`WasmiLazy`). Pulley är inte mätt och skjuts upp; tas upp bara om wasmi inte räcker efter P5. |
| Ett Askr-`step` på 3DS, mätt i ms | **Öppen.** "askr: 100 steg" byggt (`28471bf`) men inte kört på hårdvara. |
| `step` med 2 500 entiteter | **Öppen.** Bara native ECS-fallet (17,8 ms) är mätt; inget wasm-steg med 2 500 entiteter. |
| Minnesutrymme (största block, totalt ledigt) | **Öppen**, fallen läggs till av P1. |
| Budget: max entiteter, steg per sekund | **Preliminär** (ovan, ur instruktionstakt). Slutlig efter "askr: 100 steg". |

Den tidigare påbörjade kraten `p0-bench` behövs inte: testbänken och `ymer-probe` gör samma sak
och körs på både skrivbord och konsol. Den finns inte i trädet och tas inte fram igen.

## Mål och P5-underlag: var bildrutan går (2026-12-21)

**Mål (Johannes, 2026-12-21): simuleringen går i 20 Hz på gamla 3DS**, alltså högst 50 ms per
steg; ritningen interpoleras mellan stegen. 30 Hz (33 ms) är sträckmål, 15 Hz (67 ms) är
reserv. För modulen betyder det **från ca 4,0 M till ca 1,2 M wasmi-bränsle per steg** (3DS
gör ca 24 M bränsle/s i Askrs stationära läge), och då ryms ingen motortid; motorns del
(ECS, rader, kommandon, kollision) mäts av testbänkens "askr: GameRuntime 30 steg" och måste
också in under 50 ms.

Uppmätt på gamla 3DS (iteration 2b, `adb2da6`): "askr: 100 steg" (bara modulen, inspelningen
uppspelad med wasmi) **164 ms per bildruta i stationärt läge** (andra halvan; lazy och eager
lika), medel 211–226 ms, första bildrutan 4,9–6,4 s (översättning och nivåbygge), 4,02 M
bränsle per bildruta, alltså ca 24 M bränsle/s. Heap ca 50 MB (största block 51 648 kB),
heap-topp 9,7 MB. Det är ca 6 steg/s: **3,3× över 20 Hz** för modulen ensam.

Profil (PC, `cargo test -p ymer-runtime --release --test askr_profile -- --ignored
--nocapture`): Askr i rummet (seed 11, tangent D), bildrutorna 50–99, per bildruta. Kolumnen
wasmtime är ungefär wasm-instruktioner; wasmi-bränsle är 3DS-motorns mått.

| System / anrop | wasm-instr (wasmtime) | andel | wasmi-bränsle | andel |
|---|---:|---:|---:|---:|
| `ymer_ui` (modulens UI-träd, varje bildruta) | 755 071 | 62,0 % | 3 040 290 | 75,7 % |
| `player_feedback` | 174 030 | 14,3 % | 322 417 | 8,0 % |
| `simulate` | 105 680 | 8,7 % | 186 504 | 4,6 % |
| `hud` | 36 051 | 3,0 % | 76 670 | 1,9 % |
| `bag_ui` | 23 177 | 1,9 % | 47 805 | 1,2 % |
| `progress` | 21 669 | 1,8 % | 54 054 | 1,3 % |
| `stream_rooms` | 18 120 | 1,5 % | 44 666 | 1,1 % |
| 12 system till (`actions`, `net`, `net_send`, `check_run_over`, `camera_follow` ...) | 83 924 | 6,9 % | 243 253 | 6,1 % |
| **summa** | **1 217 722** | | **4 015 659** | |

Värdimporter per bildruta: `KeyDown` 7, `KeyPressed` 7, `MousePosition` 2, `MousePressed`,
`SceneCurrent`, `TimeSeconds` 1 vardera (ca 19 anrop, ca 50 µs på 3DS; försumbart). Under
de första 50 bildrutorna kostar `fill_rooms` 0,4 M instr per bildruta (nivåbygget).

Entiteter efter 100 bildrutor (2 495):

| Antal | Arketyp (komponenter) | Vad |
|---:|---|---|
| 2 457 | `Sprite`, `Transform` | Golv- och väggrutor: `floor` 1 372, `wall` 442, `floor_d` 264, `floor_b` 217 ... |
| 15 | `Health`, `HomeCell`, `Monster`, `MonsterKind`, `NetEntity`, `Sprite`, `Transform` | Monster |
| 9 | `Room`, `Transform` | Rum |
| 5 | `Layer`, `Sprite`, `Transform` | Spelarens lager (mantel, händer, ben ...) |
| 2 + 1 | `Chest` / `Merchant`, `Sprite`, `Transform` | Kistor, handlare |
| 1 + 1 + 3 | spelaren, kameran, `Run`; tre `Ui`-skärmar (HUD, väska, butik) | |

**Vad det säger P5:** (1) `ymer_ui` är tre fjärdedelar av modulen på wasmi. Att bygga och
serialisera UI-trädet bara när något ändrats (eller i 4–5 Hz för HUD-siffror) tar modulen från
ca 4,0 M till ca 1,0 M bränsle per steg, nästan hela vägen till målet; `player_feedback` och
`simulate` står för resten. (2) 98 % av entiteterna är golv- och väggrutor (2 457). De kostar
inget i modulen men all motortid som räknar transformer, bygger `RenderList` och sorterar
sprites; ett rutlager (E-16 `TileLayer`, som mätningen 2026-12-09 sköt upp "tills 3DS") eller
att bara strömma in rummen nära spelaren är det som minskar motortiden. Hur stor motortiden är
på 3DS visar "askr: GameRuntime 30 steg" (iteration 3).

### P5, iteration 4: före och efter på PC (2026-12-22)

Uppmätt på gamla 3DS före ändringarna (iteration 3, `fea1598`, "GameRuntime 30 steg", andra
halvan): **294,6 ms/steg = modul 163,6 + motor 130,9**, 4,01 M bränsle/steg, första steget ca 6,9 s.
Efter ändringarna finns bara PC-siffror; uppskattningarna nedan är inte mätta på konsolen.

`askr_profile` med wasmi lat översättning, bildrutorna 50-99. "Efter" kör `YMER_PROFILE_ARGS=
"tiles=layer"` (3DS-inställningen).

| | före | efter | |
|---|---:|---:|---:|
| Modulen, wasmi-bränsle per steg | 4 015 659 | 733 219 | 5,5x |
| Modulen, wasm-instruktioner per steg (wasmtime) | 1 217 722 | 292 375 | 4,2x |
| Modulen, ms | 1,34 | 0,34 | 3,9x |
| Motorn, ms | 1,25 | 0,09 | 14x |
| Transformer + ritlista före varje bild, ms | 0,35 | 0,016 | 22x |
| Första steget, wasmi-bränsle | 177 M | 26 M | 6,7x |
| Entiteter | 2 495 | 47 | |

**Uppskattning på 3DS:** motorn 131 ms / 14 = ca 9 ms. Modulen 31 ms räknat på bränslet (24 M/s),
42 ms räknat på PC-tiden (164 / 3,9). Alltså 40-51 ms per steg: runt 20 Hz-gränsen (50 ms) *före* ritningen,
och över delmålet 25 ms för modulen. "askr: GameRuntime 30 steg" ger svaret.

Motorn per del (ms per bildruta):

| Del | före | efter |
|---|---:|---:|
| `ymer_ui` + UI (tolkning av trädet) | 0,222 | 0,004 |
| `net` | 0,097 | 0,012 |
| `simulate` | 0,079 | 0,011 |
| `stream_rooms` | 0,072 | 0,007 |
| `progress` | 0,072 | 0,007 |
| `actions` | 0,070 | 0,008 |
| `net_send` | 0,063 | 0,010 |
| `hud` | 0,061 | 0,009 |
| `player_feedback` | 0,060 | 0,005 |
| övrigt (10 system, kollisionsbild m.m.) | 0,456 | 0,017 |
| **steget** | **1,252** | **0,090** |

Modulen per system (wasmi-bränsle per bildruta):

| System | före | efter |
|---|---:|---:|
| `ymer_ui` | 3 040 290 | 67 880 |
| `player_feedback` | 322 417 | 58 554 |
| `simulate` | 186 504 | 143 744 |
| `hud` | 76 670 | 76 242 |
| `progress` | 54 054 | 54 055 |
| `bag_ui` | 47 805 | 47 226 |
| `stream_rooms` | 44 666 | 43 349 |
| de 12 andra | 243 253 | 242 169 |

**Vad som kostade, och vad som gjordes:**

- **Motorns tid i steget berodde inte på rutorna.** Den låg jämnt fördelad över systemen, också de
  som inte läser någon entitet: `run_one` klonade hela modulens beskrivning per system (över hälften
  av tiden), slog upp kolumner och filter på nytt och tolkade varje skrivbar kolumn även när modulen
  lämnat den orörd. Nu delas beskrivningen, frågorna förbereds en gång och orörda kolumner hoppas över.
- **Rutorna kostade i ritningens förarbete och i första steget.** Med rutlager (E-16, `TileLayer`,
  `docs/abi.md`) är ett rum en entitet i stället för 273: 2 481 ritobjekt blir 271 (de som syns), i en
  följd per textur. Att spawna rutorna var 150 av första stegets 177 M bränsle.
- **Kollision:** ingen ändring behövdes. Askrs väggar är inga `Collider`; modulen frågar sitt eget rutnät.
- **HUD:en byggdes om varje bildruta** fast inget ändrats. Varje del minns sin färdiga JSON
  (`UiMemo`), och ett oförändrat träd besvaras med `=` så att motorn inte tolkar det igen. Trädet är
  byte för byte detsamma som förut.
- **`player_feedback`** sökte igenom bildnamnen som text för varje lager.

**Första steget:** det som är kvar (26 M bränsle, ca 1,1 s plus översättning) är mest nivåbygget i
`stream_rooms` (21 M). Ett tomt steg vid laddningen flyttar bara väntan: arbetet är nivåns, inte
uppvärmning. Eager översättning kostar ca 3,4 s mer vid start (3 978 mot 556 ms) och är inte värd det.
Förslag: kör första steget bakom laddskärmen (P6), och dela upp nivåbygget bara om 1-2 s stör.

**Kvar till modulmålet 25 ms (ca 0,6 M bränsle):** 19 systemanrop kostar ca 12 000 bränsle styck även
när de inget gör (0,23 M); nät- och kontosystemen (`net`, `net_send`, `account`) kan stängas av på 3DS;
sedan `simulate`.

## Iteration 5: Askr som app (P2 + P3, 2026-12-22, bygger, oprövat)

`3ds/src/bin/askr-3ds.rs` kör spelet: `GameRuntime` (wasmi lat, `--tiles layer`, plattform `3ds`) med
bild, knappar, pekskärm och sparfiler. Uppmätt före det här på gamla 3DS (iteration 4): steg 53,6 ms
(modul 36,3 + motor 17,3), ritlista 3,9 ms, första steget 2,6 s, heap-topp 5,2 MB. Appens egna siffror
(hörn, texturer, GPU) finns inte än; de kommer i `sdmc:/askr-3ds.txt`.

- **Övre skärmen 400x240:** världen i 20 px per ruta och HUD:en i skala 0,5 (800x480 punkter), så att
  G4:s halverade UI-bilder blir en bildpunkt per pixel. Text minst 8 px, på hela pixlar.
- **Undre skärmen 320x240:** toppnoder med `screen: 1` (menyer, väska, handlare, game over), tryck som
  pekare, en hjälpsida när inget är öppet, och en rad med mätvärden.
- **Plattformens filer (E-35):** `platform/3ds/` går före de vanliga (`docs/abi.md`, "Platforms").
- **Ritning:** `ymer_pica::sprites` packar bilderna i ett ark på 512x512, glyferna har ett på 256x256
  (tillsammans 1 280 kB av ca 6 MB), klipper mot `scissor` på processorn och ger ett anrop per följd
  med samma ark: 11 anrop på övre skärmen i ett rum.
- **Ett steg per bild.** Steget och ritningen delar kärna, så en interpolerad bild mellan stegen skulle
  bara ta tid från nästa steg. Det blir meningsfullt när steget är klart kortare än sin period.
- **Prövat på skrivbordet:** hela vägen utom GPU, HID och SD-kort, med en efterlikning av PICA:s
  texturläsning (Askrs `module/e2e/tests/n3ds.rs`, bilder med `ASKR_SHOTS=1`).

Kvar: nät och konto, tangentbord för textfält, laddbild vid nivåbyte (ca 2,6 s stillastående),
knappbilder A/B/X/Y i HUD:en, tryck kortare än en bildruta (HID läses en gång per bild).

## Iteration 6: CIA (P6) och P5b (2026-12-23, bygger, oprövat på konsol)

**CIA.** `3ds/package-cia.sh` gör `askr-3ds.cia` av samma `.elf` som `.3dsx`-filen; titel-ID, installation och
avinstallation står i `3ds/README.md`. Kontrollerad med `ctrtool`, aldrig installerad härifrån.

**P5b, uppmätt på PC** (`askr_profile`, `tiles=layer`, bildrutorna 50-99; wasmi lat översättning):

| Per steg | före | efter |
|---|---:|---:|
| Modulen, wasm-instruktioner (wasmtime) | 292 435 | 157 799 |
| Modulen, wasmi-bränsle | 733 435 | 357 885 |
| Modulen, ms | 0,26 | 0,13 |
| Motorn, ms | 0,075 | 0,037 |
| Första steget, wasmi-bränsle | 26,5 M | 21,1 M |
| Tolken byggd som på 3DS (`"s"` mot `wasmi` på 3), modulen uppspelad, ms | 0,218 | 0,127 |

**Uppskattning på gamla 3DS** (ur 36,3 + 17,3 ms): modul ca 18 + motor ca 9 = **ca 27 ms per steg**, och
kortare om tolkens `opt-level = 3` ger något på ARM11 (på PC 42 %, men konsolens instruktionscache är 16 kB, så
det räknas inte med). Delmålet 35 ms bör hålla; `sdmc:/askr-3ds.txt` ger svaret.

- **Wasmi-bränslet överskattar korta anrop.** Ett tomt anrop kostade 12 100 i wasmi-bränsle men 2 600
  instruktioner. Troligen debiterar wasmi ett helt block i förväg även när funktionen går ur tidigt. Räkna i
  wasmtime-bränsle eller tid. De 19 tomgångsanropen var alltså en mindre post än iteration 4 trodde.
- **Allokeringar** (en fjärdedel av modulen): `ymer_core::guest::FastAlloc`, en fri lista per storleksklass.
- **`Rows::field`** sökte på text varje gång; nu minns frågan svaren i den ordning systemet frågar.
- **Modulen** byggs med `opt-level = 3`; `simulate` slog upp samma fält per monster.
- **Motorn:** raderna skrivs direkt i bloben, en fråga som kommer tillbaka orörd hoppas över i ett svep,
  indatablocket i modulen återanvänds, och id-tabellerna har en enkel hash.
- **Nät och konto stängdes inte av på 3DS:** `net` och `net_send` gick redan ur direkt i solo, och är nu tillsammans
  ca 0,007 av modulens 0,13 ms. En egen gren för plattformen är inte värd det.

Utdata är oförändrad: `engine_parity` ger samma hash (`f06a88234ef32e45`) med gamla och nya modulen, och 100
inspelade bildrutor spelas upp byte för byte lika. Taket är Askrs `p5.rs`, 170 000 per steg.

## Faser

| Fas | Innehåll | Utgång | Tid |
|---|---|---|---|
| P0 Mätning | Bygg `wasmi` (och Pulley) för `armv6k-nintendo-3ds`. Kör Askrs `askr_module.wasm` headless på en riktig 3DS: ett `step` i rum med 2 500 entiteter, mät ms. Ta även en syntetisk tolkmätning (fib, minnesloop) för jämförelse med PC. | Siffror på riktig hårdvara, valt wasm-läge, budget: max entiteter, steg per sekund. Beslutspunkt: går Askr oförändrat, eller krävs lägre entitetstal / 30 Hz / färre system? | 8 h + hårdvarutid |
| P1 Runtime utan wasmtime | `ymer-runtime` delas i `GameRuntime` (plattformsoberoende) och en `WasmEngine`-trait; `wasmtime` och `wasmi` som funktioner. `ymer-core` med `guest`-ABI orört. Bygger för 3DS (std via `-Z build-std`). | `GameRuntime` startar `askr_module.wasm` i `ymer-3ds` | 14 h |
| P2 Plattformslager | Indata (HID: knappar, cirkelplatta, tryckskärm som pekare E-14), lagring på SD-kortet (`storage`), tid, `platform() = "3ds"`, nätverk: `net_*`/`http_*` över `soc` (E-11/E-12); HTTPS mot kontoservern kräver TLS på 3DS (se beslut 3). | Alla `GameRuntime`-anrop har en 3DS-implementation eller ett tydligt `unsupported` | 14 h |
| P3 Rendering | `RenderList` → `Citro3dBackend`: sprites som quads (unlit, E-32), UI-lista, scissor för letterbox (E-34), två skärmar (`Ui.screen`, E-35), textatlas för text. Sprite-batching: en draw per textur. Texturbudget 6 MB: atlaser i tvåpotenser. | Askrs provrum ritas på övre skärmen, väska/meny på undre | 20 h |
| P4 Grafik G4 | 20 px per ruta i `assets/platform/3ds/art/` (E-35): nedskalad ur 64 px och efterputsad för hand; UI-bilder halverade (slots ca 24 px, ikoner 16 px, text 10 pt). Vy 20 × 12 rutor (400×240, 20 px), nästan PC:ns 20 × 11,25. Färgdjup: RGBA5551/RGB565 där alfa inte behövs (halverar minnet). | Bildark i provrum, texturminne under budget | 12 h |
| P5 Prestanda | Se "Mål och P5-underlag": UI-trädet bara vid ändring (75 % av modulen), rutlager eller färre strömmade rum (98 % av entiteterna är rutor), sedan `player_feedback`/`simulate`; färre per-bildruta-frågor (E-33 finns). | Simulering i 20 Hz (högst 50 ms/steg, ritning interpolerad) på gamla 3DS; 30 Hz sträckmål, 15 Hz reserv | 12 h |
| P6 Paketering | `.3dsx` (och `.cia` senare), `game.pak` i `romfs` eller på SD, ikon/banner. `cargo 3ds`-bygge i CI-liknande skript. | En fil att lägga på SD-kortet | 6 h |
| P7 Hårdvarutest | Johannes filmar; checklista: start, rum, strid, väska, handlare, spara, ladda, konto (om nät). | Rapport med fynd | 8 h |

Summa ca 95 h plus hårdvarutid.

## Beslut som behövs (förslag inom parentes)

1. **Spelvy (beslutat 2026-12-19): 20 px per ruta, 20 × 12 rutor.** Risk: figurerna blir små (ca 20 px); avgörs av test på konsolen, fallback 24 px.
2. **Wasm-motor (preliminärt 2026-12-21): `wasmi` med lat kompilering.** Pulley är inte mätt; tas upp bara om wasmi inte räcker efter P5.
3. **Konto på 3DS:** 3DS-TLS är begränsat. Förslag: konto och synk går via en liten HTTP-brygga
   (servern accepterar `http` på lokalt nät/bakom proxy) eller så är 3DS-versionen först offline med
   lokal sparfil. Flerspelare (E7) på 3DS är utanför första versionen.
4. **Ljud:** inget i 2.0; 3DS likadant.
5. **Gamla 3DS som mål, New 3DS som bonus** (förslag).

## Ej mål för första 3DS-versionen

Flerspelare, mods med kod, kontoserver över HTTPS, 3D-effekten (stereoskopi), ljud.
