# Ymer på Nintendo 3DS

Motorns tredje renderarbackend, efter wgpu och mjukvarurasteriseraren.
Egen workspace — skrivbordsbygget ska inte behöva känna
till en tier 3-plattform.

## Vad som krävs

```sh
# devkitPro med 3DS-verktygen
brew install --cask devkitpro-pacman          # macOS
sudo dkp-pacman -S 3ds-dev                    # libctru, citro3d, picasso, 3dslink

# Rust-sidan
cargo install cargo-3ds                        # 0.1.5 är prövad
```

Utan `dkp-pacman` (t.ex. i en sandlåda) går `opt/devkitpro` att packa upp
ur Docker Hub-avbildningen `devkitpro/devkitarm` utan Docker; receptet står
i `CLAUDE.md` i den här mappen. Prövat med devkitARM 16.1 och picasso 2.7.2.

`rust-toolchain.toml` låser **`nightly-2026-12-06`** med `rust-src`. Nyare
nightly bryter std för 3DS, äldre saknar `allocator_ext` som ctru-rs
behöver. `armv6k-nintendo-3ds` är tier 3, så std byggs ur källkoden med
`-Z build-std`; det sköts av `.cargo/config.toml` och behöver inget av dig.

Samma fil pekar ut `DEVKITPRO=/opt/devkitpro`, för `citro3d-macros` läser
den variabeln med `env!` — vid kompilering, inte vid körning — och
devkitPro sätter den bara i skalprofilen. Ligger devkitPro någon
annanstans hos dig räcker det att exportera variabeln i skalet: ett värde
som redan finns vinner över filens. `picasso` och `arm-none-eabi-*` måste
ligga i `PATH` (`$DEVKITPRO/tools/bin` och `$DEVKITARM/bin`).

## Bygga och köra

```sh
cd 3ds
cargo 3ds build --release        # ger ymer-3ds.3dsx
cargo 3ds run --release          # via 3dslink till en konsol i nätverket
```

För Citra/Azahar: öppna `target/armv6k-nintendo-3ds/release/ymer-3ds.3dsx`
(eller under `$CARGO_TARGET_DIR` om den är satt).

## Vad demon visar

Samma scen som skrivbordets `cargo run -p ymer-render-soft --example
topscreen`: rutig mark, sex kuber i en trappa, en list i skärmrymd.
Kameran svänger långsamt. START avslutar.

Att det är *samma* scen är avsiktligt. Lägg bilderna bredvid varandra —
håller sömmen ser de likadana ut, och skiljer de sig säger skillnaden var
felet sitter.

## Hur den skiljer sig från skrivbordet

**Ljuset räknas per vertex.** PICA200 har ingen fragment-shader, bara en
kombinator med sex steg. Motorns ljusformel bor därför i
`assets/ymer.v.pica` och resultatet kommer ut som vertexfärg. Gouraud i
stället för Phong: på kuber identiskt, på mjukt skuggade meshar bryts
ljuset vid hörnen.

Det betyder också att formeln finns på två ställen — i `ymer_gfx::shade`
och i shadern. Ändras den ena måste den andra följa med. Det är den
dyraste dubbleringen i den här mappen.

**Texturer måste vara tvåpotenser** mellan 8 och 1024, lagrade i
8x8-brickor med Morton-ordning och ABGR-byteordning. `ymer-pica` sköter
omläggningen och är testad på skrivbordet — tolv tester, för det är den
sortens kod där ett fel ger en bild som ser nästan rätt ut.

**Index är 16 bitar.** En mesh med fler än 65 536 hörn avvisas när den
laddas, med ett meddelande, i stället för att tyst tappa geometri.

**Skärmen är roterad.** Framebufferten är 240x400, inte 400x240.

## Oprövat

**Bygger, men har aldrig körts.** `cargo 3ds build --release` ger en
`.3dsx` (2026-12-20, nightly-2026-12-06, devkitARM 16.1) och `cargo 3ds
clippy` är tyst, och shadern assembleras med `picasso`. Det är allt som är
visat. Ingenting nedan är prövat på hårdvara eller i emulator, och inget
räknas som fungerande förrän det är det.

Det API:t som bekräftats av kompilatorn: `Matrix4::from_rows` (tar
`[FVec4; 4]`), `draw_elements` (kräver `Vec<I, LinearAllocator>`),
`Info::add` (äger bufferten), `TextureParameters::new_2d`, `Face`,
`texenv`-kedjan, `bind_vertex_uniform` (tar matrisen by value),
`Program::get_vertex_uniform`, `Library::get` (ger `Option`) och
`Frame<'a>`-livstiden.

| Vad | Var | Varför osäkert |
|---|---|---|
| Skärmrotationen | `SCREEN_TURNS` i `backend.rs` | Tre kvartsvarv, för det blev rätt på hårdvara i en tidigare, opushad version. Här oprövat. Ligger scenen på högkant eller upp och ner är det talet som ska ändras. |
| Djupleden | `pica_depth` och `UI_DEPTH` | DirectX-z läggs om till PICA:s -w..0 (z' = z - w) så att det stämmer med citro3d:s `DepthMap(-1, 0)` och `GPU_GREATER`. Härlett ur citro3d-källan, inte sett. Syns ingenting alls, börja här. Motorns tre djuplägen (testa+skriv, bara testa, strunta i) finns inte. |
| Klarfärgen | `main.rs`, `>> 8` | BGR8 och 24-bitars minnesfyllning, läst ur `libcitro3d.a`. Är bakgrunden blågrön i stället för mörkt blågrå är skiftet fel. |
| Gammakodningen | slutet av `ymer.v.pica` | Vertexfärgen kodas med 1/2.2 efter ljuset. Ser allt urblekt ut kodas det två gånger. |
| UV:ns v-riktning | `ymer_pica::tile_rgba8` | Ingen vändning görs. Kommer texturerna upp och ner är det raden som skriver `out[to..]` som ska läsa `height - 1 - y`. |
| Byteordningen ABGR | samma funktion | Dokumentationen säger `Rgba8`; hårdvaran lagrar ABGR. Är rött och blått utbytta är det de fyra raderna. |
| Alfablandning | `draw` | Ingen blandning sätts upp utöver citro3d:s standard. Listen i skärmrymd har alfa 0.85. |

Ordningen i tabellen är den jag skulle felsöka i. Rotationen och djupleden
avgör om något ritas alls; resten avgör om det ritas *rätt*.

## När det inte startar

`Console::new` på undre skärmen är kvar med flit: `println!` hamnar där.
Går GPU-starten fel skrivs felet ut och programmet väntar på START i
stället för att stänga sig, så meddelandet hinner läsas.

## Askr som CIA (ikon på HOME-menyn)

**Bygger och är kontrollerad med `ctrtool`, men har aldrig installerats på en konsol härifrån.**

```sh
cargo 3ds build --release        # ger askr-3ds.elf (miljön: CLAUDE.md)
./package-cia.sh                 # ger askr-3ds.cia bredvid .elf-filen
ASKR_CIA_VERSION=0.2 ./package-cia.sh    # höj för varje ny utgåva
```

Verktygen är `makerom` och `ctrtool` (Project_CTR) och `bannertool`, byggda ur källkod i
`/home/claude/ctr-tools` (`make deps && make` i `makerom` och `ctrtool`); `MAKEROM`, `CTRTOOL` och
`BANNERTOOL` pekar ut andra. Skriptet stannar om titel-ID, version, SD-rättigheten, tjänsterna
eller någon hash är fel. Tre signaturer är alltid `(FAIL)`: de kräver Nintendos nycklar.

| | |
|---|---|
| Titel-ID | `000400000FA5C200` (UniqueId `0xFA5C2`). Ligger i 0xF8000-0xFEFFF, som 3dbrew kallar "evaluation", alltså utanför området för sålda program, och finns inte i 3dbrews titellista. Hembryggda titlar har inget centralt register, så en krock går inte att utesluta. Byt det aldrig: då blir nästa utgåva en ny titel i stället för en uppdatering. |
| Rättigheter | `cia/askr.rsf`. Ingen `-desc` till makerom: mallen skriver över RSF-filens tjänster, och utan `ps:ps` får `HashMap` inget slumpfrö. |
| Ikon, banner | `cia/icon.png` (48x48) och `cia/banner.png` (256x128), ritade av Askrs `tools/art/icon_3ds.py`. Bannerns ljud är tystnad. |
| Spelet | `game.pak` är inbäddat, som i `.3dsx`. `sdmc:/3ds/askr/game.pak` går före om den finns. |
| Sparfiler | `sdmc:/3ds/askr/saves/`, samma som `.3dsx`-versionen; loggen är `sdmc:/askr-3ds.txt`. |

**Installera.** Kräver en konsol med anpassad firmware (Luma3DS) och installeraren FBI; utan den
vägrar konsolen filen, för den är inte signerad av Nintendo.

1. Lägg `askr-3ds.cia` på SD-kortet, t.ex. i `sdmc:/cias/`.
2. Starta FBI, välj *SD*, gå till filen och välj *Install CIA* (eller *Install and delete CIA*).
3. Gå till HOME-menyn: Askr ligger som en ny inslagen titel. Starta den.

En ny version installeras likadant ovanpå den gamla; sparfilerna rörs inte.

**Avinstallera.** FBI: *Titles*, Askr, *Delete Title*. Eller Systeminställningar, Datahantering,
Nintendo 3DS, Program. Sparfilerna och loggen ligger kvar på kortet; ta bort `3ds/askr/` och
`askr-3ds.txt` för hand om de ska bort.

## Testbänken (`ymer-testbed.3dsx`)

Byggs av samma `cargo 3ds build --release` som demon. Undre skärmen är en
meny: tryck på ett test (eller upp/ned och A), X kör alla, START avslutar.
Övre skärmen visar bildfrekvens, heap (räknande allokator) mot heapens
gräns och linjärminnets storlek hela tiden, och detaljerna för senaste körningen (tid, bränsle
och M instr/s, värdanrop/s, linjärt minne, heap före/efter/topp). Varje
körning läggs till i `sdmc:/ymer-testbed.txt`.

Fallen ligger i `crates/ymer-probe` och körs också på skrivbordet:
`cargo test -p ymer-probe --release --test cases -- --nocapture`.
`askr_module.wasm`, `game.pak` och en inspelning av Askrs första 100
bildrutor (`askr-100.trace.zst`, skriven av `cargo test -p ymer-runtime
--release --test engine_parity`) bäddas in av `build.rs`
(`YMER_TESTBED_WASM`, `YMER_TESTBED_PAK`, `YMER_TESTBED_TRACE`); filer i
`sdmc:/3ds/askr/` vinner vid körning. Posterna "askr: 100 steg" spelar upp
inspelningen med `ymer_script::GameModule` på wasmi: modulens del av varje
bildruta (alla system och UI:t; värdsvaren ur inspelningen), utan ECS,
radbygge och rendering, och kräver samma utdata som wasmtime gav. Posterna
"askr: GameRuntime" kör hela steget med `ymer-game` (wasmi, utan native nät,
minneslagring) och delar tiden i modul (anrop inklusive värdfunktioner) och
motor (resten). Varje nytt hinder som löses för 3DS ska få ett fall
här, så att regressioner syns på konsolen.

Minnet: libctru delar appminnet (64 MB på en gammal 3DS) vid start, utan
inställning hälften var och linjärminnet högst 32 MiB, alltså ca 28 MB heap.
Testbänken sätter `__ctru_linear_heap_size` till 8 MiB (den ritar bara text),
så heapen får resten. Tar minnet slut skriver en `alloc_error_hook` storleken,
fallet och heapen på skärmen och i rapporten och väntar på START, i stället för
standardtexten "memory allocation of N bytes failed". `ymer-probe`s test
`heap_budget` håller varje fall under 16 MB topp och 8 MB per allokering på
skrivbordet.

`ymer-pak` bygger utan C-zstd på 3DS (`zstd-sys` går inte igenom GCC 16):
utan funktionen `native-zstd` packas ramar upp med ren Rust (`ruzstd`) och
nya arkiv skrivs okomprimerade. Skrivbordets krates slår på `native-zstd`.
