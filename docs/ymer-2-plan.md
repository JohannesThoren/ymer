# Ymer 2.0 – plan

Status: UTKAST för godkännande. Ingen kod är skriven. Uppskattningarna är mina och är inte mätta.

## Vision

En runtime (`GameRuntime`) som laddar vilket Ymer-spel som helst. Runtimen äger
allt motorspecifikt. Spelet är en Rust-modul kompilerad till `wasm32` som äger
allt spelspecifikt. Runtimen känner inte till projekt, bara spelpaket. Editorn
är en egen sak: den öppnar projekt (en mapp med `project.ymer` i roten, som
Ymer själv genererar), är på engelska och exporterar projektet till ett
spelpaket som runtimen kan köra.

(Varför 2.0 och inte en ombyggnad av 1.x: Johannes svarade 2026-12-07: många stora saker ändras som förstör kompatibiliteten mellan 1.0 och 2.0. Vad som räknas som misslyckande är fortfarande öppet, se Anti-mål.)

Detta dokument är hela planen. Det ersätter `design-project-ymer.md`, vars
innehåll finns här.

## Vad Johannes har bestämt om 2.0

Det här är hans krav, i hans ordning. Allt i resten av planen bygger på dem.

1. Runtimen finns för att ladda dynamiskt. Spelmodulen är ren Rust som kompileras
   till wasm. All kod ska vara Rust: QuickJS och TypeScript tas bort helt.
2. Runtimen äger allt motorspecifikt (värld och entiteter, motorkomponenter,
   rendering, input, tid, fysik, UI, scenladdning och sparning). Modulen äger
   allt spelspecifikt (regler, spelets komponenttyper, system, data).
3. Ymer 2.0 går före allt annat: motorn byggs om i stort, och det ska inte
   behövas någon ny krate för det (han beskrev att det skulle fungera så från
   början).
4. Planen för Ymer 2.0 innehåller inget spelspecifikt. Spel byggs på Ymer i
   egna planer. Ett litet referensprojekt (utanför motorns källträd, se Mål 5) är
   motorns acceptanstest.
5. En ny editor skrivs från noll (den gamla skrotas). Den kan öppna Ymer-projekt
   och är på engelska, liksom filformatet och alla texter.
6. Ett projekt har en `project.ymer` i roten. Ymer genererar den själv, ingen
   skriver den för hand. Filen är bara editorns; runtimen läser den inte.
7. Runtime-typen heter `GameRuntime` eller `Runtime`, inte `ProjectRuntime`.
8. Scener: varje nivå är en scen, huvudmenyn är en scen och varje körning har en
   egen scen (genererad, kan sparas som `.ron`). Objekt i en scen kan bära
   spelkomponenter. Körningens inställningar (till exempel seed och svårighet)
   ligger som komponenter på ett objekt i körningens scen. Vad som i övrigt är
   en scen avgör spelet, inte motorn. Spelmenyer, butiker och game over är
   inte beslutade som scener.
9. Paketering måste planeras: hur ett spel exporteras, hur det ser ut, hur mods
   fungerar och om de är plattformsoberoende.
10. Motorns arkitektur ska gås igenom och 2.0 byggas efter vad som är bäst.
11. Wasmi ska övervägas som wasm-motor.
12. Processen: design, plan och sedan TDD i samma session. En ny opus-granskare
    för hela grenen i slutet och ett enda fixpass. Inget pusha utan att han
    skriver "pusha". Disken är trång: städa bara egna byggcachar.
13. Kod ska kunna kopplas till ett objekt i editorn, eller åtminstone synas
    (2026-12-07). Först: se vilken kod som är kopplad. Sedan: redigera och
    skriva koden i editorn.

## Mål

1. `project.ymer` är bara editorns fil. Ymer genererar den (`Project::create`
   och `Project::init` i `ymer-editor`, samt CLI).
2. `GameRuntime` laddar ett spel: ett spelmanifest (`game.ron`) som pekar ut
   Rust-wasm-modulen, startscenen och formatversionen.
3. Spelmodulen registrerar egna komponenttyper och system. Scenerna och
   editorn hanterar dem som motorkomponenter.
4. Editorn (engelska) öppnar projekt och kör Play genom `GameRuntime`.
5. Ett referensprojekt bevisar allt ovan (det bor utanför Ymer-repot eller i
   `examples/`, inte i en `games/`-mapp): en liten
   Rust-modul med egna komponenter och system, scener och ett UI.

## Icke-mål

- Webbeditor, och körning av moduler i webbläsaren (efter 2.0).
- Andra språk än Rust för spelkod.
- Ändringar i 3DS-backenden (`ymer-pica`) och renderingsbackenderna.

## Motorns delar och scener

Scener är en motorfunktion, inte spelspecifika.

- En scen är ett läsbart och skrivbart tillstånd för världen i RON (`.ron`):
  entiteter med motorkomponenter och modulens komponenter.
- Runtimen läser startscenen från `game.ron`, kan byta scen och kan spara den
  nuvarande världen som en scen.
- Modulen kan skapa en scen vid körning (genererad) och be runtimen spara den.
  Det är basen för att kunna spara och återuppta något som genererats.
- Objekt i scener kan bära modulens komponenter (spelkod som hör till objektet,
  inställningar, utlösare). Komponenterna registreras av modulen (schema) och
  hanteras av scener och editor som motorkomponenter.

## `project.ymer` (editorns fil)

Ett Ymer-projekt är en mapp med `project.ymer` i roten. Den nya editorn
öppnar vilken sådan mapp som helst.

Vem genererar filen: en funktionsuppsättning i `ymer-editor`.

- `Project::create(root, name)` skapar mapparna och skriver `project.ymer`.
- `Project::init(root)` lägger `project.ymer` i en mapp som redan har innehåll.
- `Project::open(root)` läser och kontrollerar den; okända framtida versioner
  vägras med ett tydligt fel.
- `Project::save()` skriver om den (editorn sparar ändringar så).

Anropare: CLI (`ymer new <namn>`, `ymer init`) och knappen "New project" i
editorn. Samma funktion, så filen får alltid samma form. Den gamla
`project.ron` ersätts; inget dubbelt format. Gamla projekt konverteras inte
automatiskt (ett engångsanrop av `ymer init` räcker).

Format (RON, engelska fältnamn):

```ron
Project(
    format: 1,
    name: "Example",
    ymer_version: "0.1.0",
    start_scene: "scenes/main_menu.scene",
    scenes_dir: "scenes",
    textures_dir: "textures",
    prefabs_dir: "prefabs",
    game: Some(Game(module: "build/game.wasm")),
)
```

`format` är filens version. `game.module` är en `wasm32`-fil som byggs från
projektets Rust-kod; editorn kan bygga om den före Play. (Fältet
`scripts_dir` från Ymer 1 utgår.)

## Spelpaketet (det runtimen läser)

`GameRuntime` läser inte `project.ymer`. Den läser ett spelmanifest, `game.ron`
(`format`, `name`, `module`, `start_scene`), och en `AssetSource` (mapp eller
`game.pak`). Editorns Play och Export genererar `game.ron` från `project.ymer`.
Namnet och fälten är mitt förslag, inte bekräftade.

## Hur modulen kopplas in

- Allt är Rust kompilerat till `wasm32`; runtimen är den enda laddaren och
  ingenting kompileras in i den. Avvisat: dynamiska bibliotek, spel som länkar
  editorn, andra gästspråk.
- Vid start registrerar modulen sina komponenttyper hos runtimen (namn, fält,
  standardvärde), så att scener och editor kan lagra och redigera dem bredvid
  motorkomponenter.
- Modulens system läser och skriver entiteter genom gränssnittet i `ymer-script`:
  runtimen serialiserar de registrerade komponenterna för matchande entiteter,
  anropar gästen, och tillämpar ändrad data plus gästens kommandobuffert
  (spawn/despawn). Rust-hjälpkod ligger i `ymer-core` bakom feature `guest`.
  Inga nya krates. Det här är största arbetet och största prestandarisken
  (ännu inte mätt).
- Öppet: lagras modulens komponenter (1) som typad data enligt schemat, som
  editorn redigerar direkt, eller (2) som ogenomskinliga bytes som bara
  modulen förstår? Min rekommendation: (1).

## Anti-mål (misslyckande även om det fungerar)

- Motorn känner till något enskilt spel.
- Nya krates utan tvingande skäl (Johannes regel).
- Långsammare per frame än Ymer 1.
- Svenska texter i editorn eller i filformaten (planen själv är på svenska).

## Ägandegräns (beslutad)

- Runtimen: värld och entiteter, motorkomponenter (Transform, Sprite,
  Collider, ...), rendering, input, tid, fysik, UI, scenladdning och sparning.
- Modulen: spelregler, spelets komponenttyper, system, speldata.

## Arkitektur (resultat av genomgången av Ymer 1)

Vad som redan stämmer med målet:

- Runnern är motorn (nu `games/ymer-play`): den kör `game.pak`, en `.pak` eller en
  projektmapp. Filåtkomsten går genom `AssetSource` (lösa filer eller arkiv).
- Renderingen är skild från världen: `RenderList` in, och `Backend`-gränsen
  i `ymer-gfx` har två implementationer (wgpu, CPU). 3DS-datan ligger i
  `ymer-pica`.
- Wasm-gränsen är redan batch plus kommandobuffert. Värdfunktioner med
  `&mut World` valdes bort med flit (aliasing, `unsafe`). Det behålls.

Vad som avviker från målet:

1. Laddningsvägen finns två gånger: `PlayMode` i editorn och `ScriptHost` i
   runtimen. (`Project` och `project.ymer` ska fortsätta ligga i editorn.)
2. Skriptlagret är QuickJS och TypeScript (`scripthost`, `ymer-ts`, `ymer-script`, `ymer-mod-web`), vilket inte är Rust. Det ska bort.
3. `ymer-core` beror på `ymer-ui` (resurserna `UiDocument` och `UiEvents`).
   Kärnan ska inte känna till UI.
4. Rust-spel som länkar runtimen (nu `games/stad`, `games/pussel`) använder
   `App`-byggaren. Det är en annan väg än runner plus modul.

Så här byggs 2.0:

1. **En laddningsväg.** `GameRuntime` i `ymer-runtime`: ett spelmanifest
   (`game.ron`) plus en `AssetSource` blir en körbar värld. Runtimen vet inget
   om `project.ymer`; editorn översätter sitt projekt till ett manifest. Runnern, editorns Play och tester
   använder samma kod. `PlayMode` och `ScriptHost` slås ihop.
2. **En sorts gäst: Rust-wasm-modulen.** QuickJS och TypeScript tas bort (se
   Borttag). `wasmtime`-koden i `ymer-script` återanvänds för modulerna.
3. **Modulens kontrakt.** Vid `init` registrerar modulen sina komponenter
   (schema) och sina system (vilka komponenter, läs eller skriv). Värden
   samlar kolumnerna, anropar `run_system(id, dt, ptr, len)`, och tillämpar
   resultatet. Kodningen mäts i fas 0.
4. **Lagerfix.** `UiDocument` och `UiEvents` flyttas från `ymer-core` till
   `ymer-runtime`.
5. **`App`-byggaren blir intern.** Runnern och editorn använder den. Spel
   skrivs som moduler.

## Borttag av `games/`-mappen

Johannes: ta bort `games/`-mappen; editorn ska inte ha något sådant begrepp.

- Motorrepot innehåller motor, runtime, editor och dokumentation, inga spel.
  `games/stad`, `games/pussel`, `games/web-sprite` och `games/sandbox` tas bort ur
  repot i fas 1 (de finns kvar på grenen `ymer-1`).
- Runnern (nu `games/ymer-play`) blir en binär i `ymer-runtime` (ingen ny krate).
- Referensprojektet i fas 4 skrivs om som ett vanligt Ymer-projekt och läggs i
  `examples/` eller i ett eget repo, inte i en `games/`-mapp.
- Editorn har ingen spellista, ingen spelmapp och ingen launcher. Den öppnar ett
  projekt via mapp och `project.ymer`. `launcher.rs` i `ymer-runtime` och
  spellistan i gamla editorn tas bort.
- Jag tar inte bort något ur arbetsträdet förrän fas 1 och grenen `ymer-1`
  finns.

## Borttag av QuickJS och TypeScript

Tas bort i fas 1, före allt nytt (grenen `ymer-1` skapas först):

- `scripthost` (QuickJS i wasm, ca 550 rader) och `ymer-ts` (ca 130 rader).
- `ymer-mod-web` (JS-värden för webben) och `ymer-runtime/src/web_mods.rs`.
- Skriptdelen av `ymer-script` (QuickJS-körningen); `wasmtime`-delen och
  `modhost.rs` granskas och återanvänds för modulerna.
- Hela den gamla editorn (`ymer-editor`, ca 4 400 rader; finns kvar på `ymer-1`).
- `ymer-runtime/src/scripts.rs`, `ymer-editor/src/play.rs` (ersätts av
  `GameRuntime`) och `ymer-scene/src/typescript.rs` (`engine.d.ts`).
- Komponenten `Script`, `ScriptHost`-traiten i `ymer-mod`, konsolskript
  (`with_console_scripting`), skriptexempel och tester, `docs/skript.md`.
- Beroendena `oxc` och `rquickjs`.

Berörs men migreras inte här: `games/stad`, `games/pussel` (de försvinner med
`games/`-mappen, se nedan) och Askrs
`scripting.rs`.

## Paketering

Det som finns i Ymer 1: `ymer-pak` (arkivformatet `.pak`: ett index, zstd per
fil bara när det lönar sig, crc32, sorterad ordning så att samma indata ger
samma bytes), `ModPack` (mapp eller `.pak` med `mod.json`, `digest()` för att
två spelare ska kunna lita på att de har samma innehåll) och exporten i
editorn (`export.rs`: körbar runner + `script_host.wasm` + `game.pak`).

För 2.0:

1. **Ett projekt exporteras till en `game.pak`.** I roten ligger `game.ron`
   (spelmanifestet, som editorns export genererar från `project.ymer`);
   spelmodulen (`.wasm`), scenerna och tillgångarna ligger i samma arkiv.
   `project.ymer` följer inte med.
2. **En exporterad spelmapp är två filer:** `<namn>[.exe]` (runnern, alltså
   runtimen) och `game.pak`.
3. **Runnern kör antingen en spelmapp (med `game.ron`) eller en `.pak`.** Samma
   kod, så att det som körs i editorns Play är det som exporteras.
4. **Versioner:** `game.ron` har `format` och modulen har `abi_version`.
   Runnern vägrar att starta en modul den inte stöder, med ett begripligt fel.
   Att uppdatera motorn i ett utgivet spel är att byta ut runnern.
5. **Identitet:** `digest()` över arkivet (och över modulen) kan användas av
   spel som vill att alla spelare kör samma innehåll. Motorn erbjuder
   funktionen och tolkar den inte.

Editorns Export bygger modulen (`cargo build --target wasm32-unknown-unknown
--release`), packar projektet och kopierar runnern.

Utanför 2.0: AOT-kompilering av modulen, optimering med `wasm-opt`, signering,
paketering för 3DS och webben. `.pak`-formatet ska inte hindra dem.

## Plattformar och mods

- **Mods** (`ModPack`, mapp eller `.pak`) innehåller data, scener, tillgångar och kan innehålla kod och logik som egen wasm-modul (Johannes, 2026-12-07; se beslut 6 och E-27).
  Samma bytes fungerar på alla plattformar, och paketläsningen finns redan för
  webben (`from_pak_bytes`).
- **Spelmodulen är en `.wasm`-fil** och är plattformsoberoende som fil, men varje
  plattform behöver en wasm-motor som kör den:
  - Desktop: `wasmtime` (används redan).
  - Plattformar utan JIT: `wasmtime` har tolken Pulley, som är standard för
    värdar utan Cranelift-backend (verifierat i dokumentationen). Den är
    långsammare. Om den bygger och ryms på 3DS är inte provat.
  - Webben: webbläsarens egen WebAssembly. Då måste runtimen (själv wasm)
    instansiera en andra modul via JS. Inte provat.
- **Wasmi som kandidat.** Wasmi är en ren Rust-tolk för wasm med no_std-stöd,
  deterministisk körning och inbyggd bränslemätning (från deras
  dokumentation). Den kan köra på alla plattformar Rust når, utan JIT, och
  den är mycket lättare att bygga än `wasmtime` (Cranelift tar över tio
  sekunder i debug enligt `arkitektur.md`). Nackdelen väntas vara hastighet;
  den är inte mätt för det här fallet.
- 2.0 kör moduler på desktop. Webben och 3DS är utanför 2.0, men gränssnittet
  mellan runtime och modul får inte anta wasmtime-specifika saker.
- **Fler plattformar efter Askr (Johannes, 2026-12-07):** när Askr har portats
  till Ymer 2.0 (paritet och cutover) börjar arbetet med att få Ymer 2.0 att
  bygga för andra plattformar, till exempel Nintendo 3DS. Det blir en egen fas
  med eget designdokument: vilken wasm-motor (`wasmi` eller Pulley) som ryms och
  är snabb nog, ett plattformslager under runtimen (fönster, indata, ljud,
  lagring, rendering via plattformens backend, till exempel `ymer-pica` för
  3DS), minnes- och tidsbudget, och att samma `game.pak` körs oförändrat. Webben
  för Askr hör också hit (E-19) men är inget krav nu.

## Så ser en utgåva ut

```text
mitt-spel/
  mitt-spel[.exe]     runnern (runtimen); samma fil för alla spel
  game.pak            game.ron, spelmodulen (.wasm), scener, tillgångar
  mods/               valfri; en .pak per mod
    snygga-vapen.pak  mod.json + data, scener, tillgångar
```

- Ett spel levereras som två filer plus en valfri `mods/`-mapp.
- En mod är en `.pak` med `mod.json` (`id`, `version`, `api`). Förslag: `mod.json`
  får fälten `game` (spelnamnet i `game.ron`) och `ymer` (lägsta version), så att en mod för
  ett annat spel eller en för ny motor vägras med ett tydligt fel.
- Mods lagras ovanpå spelets filer: det som spelet läser via värdens filfunktioner
  ger modens fil om den finns, annars spelets. Vad filerna betyder bestämmer
  spelmodulen, inte motorn.
- Mods byter data, scener och tillgångar och kan lägga till egna wasm-moduler med kod (beslut 6, E-27).
- Var installerade mods ligger på disk, och hur de aktiveras, avgörs i fas 1
  utifrån `mod_store.rs` (`launcher.rs` tas bort), som jag inte har läst noga.

## Faser

### Fas 0 – utgår (Johannes: ingen mätning, börja bygga)

- Gränsen byggs binär från start (ruling 2). Motorn är `wasmtime`, bakom ett litet
  gränssnitt så att `wasmi` kan provas senare (ruling 7). Grenar: `ymer-1`
  (Ymer 1, orörd) och `ymer-2` (allt arbete).

### Fas 1 – borttag, projektet och modulgränssnittet (ca 16 h)

- `GameRuntime` i `ymer-runtime` ersätter `PlayMode` och `ScriptHost`. Den läser
  `game.ron` (`GameManifest`: `format`, `name`, `module`, `start_scene`).
  `Project` och `project.ymer` byggs om i den nya editorn, inte i runtimen.
- Skapa grenen `ymer-1`, sedan borttag av `games/`-mappen (runnern flyttas till
  `ymer-runtime`) och av QuickJS och TypeScript (se Borttag).
- `UiDocument` och `UiEvents` flyttas ut ur `ymer-core`. CLI `ymer new` och `ymer init` (hör till editorn, skapar `project.ymer`).
- Gästgränssnitt v1 med version: komponentdata binärt per frame, kommandobuffert
  (spawn/despawn), värdfunktioner för input, tid, logg, nät och lagring.
- Rust-hjälpkod för moduler i `ymer-core` bakom feature `guest`.
- `GameModule`-laddare i `ymer-runtime`, med wasmtime från `ymer-script`.
- Test: en leksaksmodul kompileras till `wasm32` och körs i ett test.

### Fas 2 – spelkomponenter och scener (ca 8 h)

- `TypeRegistry::register_dynamic(namn, schema, standardvärde)`.
- Scener sparar och laddar modulens komponenter. Editorns inspektor visar dem.
- UI över gränsen: modulen lämnar ett UI-träd, runtimen ritar det och
  skickar tillbaka klick (spel behöver HUD och menyer).

### Fas 3 – ny editor och export (ca 24 h)

- Den gamla editorn skrotas (finns kvar på grenen `ymer-1`). En ny editor
  skrivs från noll i krate:n `ymer-editor` (samma namn, ingen ny krate), på
  engelska, byggd på `ymer-ui` och `GameRuntime`. `Project` (`project.ymer`) bor här.
- Play kör modulen i samma runtime. Knapp för att bygga om modulen.
- Inget kopieras från den gamla editorn; den läses bara som idéförråd.
  Det som är motorfunktion och inte editor (till exempel glTF-import) byggs om
  i runtimen eller i den nya editorn, efter behov.
- Export: bygger modulen, genererar `game.ron` från `project.ymer`, packar
  `game.pak`, kopierar runnern (se Paketering).
- Runnern kan köra både en projektmapp och en `.pak`.

### Fas 4 – referensprojekt, dokumentation och städning (ca 10 h)

- Referensprojektet (nuvarande `games/sandbox` flyttas) blir en Rust-modul som använder allt: egna komponenter,
  system, scener, UI och nät. Det är motorns acceptanstest.
- Dokumentation på engelska; `docs/` skrivs om för 2.0.

Totalt ca 58 h utan Fas 0, med stor osäkerhet.

## Rulings (mina beslut tills Johannes säger annat)

1. QuickJS och TypeScript tas bort i början av fas 1, eftersom all kod är Rust
   (Johannes). Ymer 1 bevaras på en lokal gren `ymer-1` innan borttaget; ingenting
   pushas. Kostnad om fel: spel som använder skript (Askr, `games/stad`,
   `games/pussel`) bygger inte mot 2.0 förrän de migrerats.
11. `games/`-mappen tas bort i fas 1 efter att `ymer-1` finns; runnern flyttas
    till `ymer-runtime`. Kostnad om fel: runnern och exempelspelen måste
    flyttas tillbaka.
2. Gränsen mellan modul och runtime blir binär från start, ingen mätning
   (Johannes). Kostnad om fel: en mer osmidig gräns än JSON för modulförfattaren;
   hjälpkoden i `guest` döljer det.
3. Spel byggs på Ymer i egna planer. Ymer 2.0 innehåller inget spelspecifikt.
4. Inget pushas utan att Johannes skriver "pusha".
5. Spelmodulen ligger inne i `game.pak`, inte som en separat fil. Kostnad om
   fel: liten, bara sökvägen i `game.ron`.
6. (Beslutat av Johannes 2026-12-07.) Mods kan innehålla kod och logik, inte bara data: en mod kan leverera en egen wasm-modul med samma ABI och sandlåda (egna komponenter och system, körs efter spelets), vilket ersätter Ymer 1:s JS-hooks. Mods kan också byta data, scener och tillgångar.
   Kostnad om fel: moddare kan inte ändra spelets logik förrän senare.
7. Wasm-motorn är `wasmtime` (finns redan) bakom ett litet gränssnitt; `wasmi`
   provas senare för plattformar utan JIT. Kostnad om fel: motorbyte senare,
   avgränsat till gränssnittet.
8. `project.ymer` är bara editorns fil och följer inte med i utgåvan. Runtimen
   läser ett eget spelmanifest, `game.ron`, som editorns export genererar. Namnet
   och innehållet i `game.ron` är mitt förslag. Kostnad om fel: byte av filnamn
   och fält, inget mer.
9. Runtime-typen heter `GameRuntime` (Johannes: inte `ProjectRuntime`).
10. Modulens komponenter lagras som typad data enligt schemat. Kostnad om fel:
    omtag av scenformatet för modulkomponenter.

## Editorn (ny, från noll)

- Skrivs i `ymer-editor` (samma krate, inga nya), på engelska, på `ymer-ui` och
  `GameRuntime`. Den gamla finns kvar på grenen `ymer-1` och läses bara som
  idéförråd; inget kopieras.
- Öppnar projektmappar via `project.ymer`. Visar alla entiteter (runtimen äger
  dem), inklusive modulens komponenter.
- Play kör modulen i samma runtime. Export packar spelet (se Paketering).
- Vilka tre funktioner som kommer först är inte bestämt (se Öppna frågor).
- Kod och objekt (Johannes, 2026-12-07): kod är modulens system och komponenter.
  Steg 1 (pågår): inspektorn har en Code-sektion som visar vilka system som
  gäller för det markerade objektet (läser/skriver), samt lägg till och ta bort
  komponent, med modulens schema inläst utan att spelet startas.
  Steg 2 (efter steg 1): redigera och skriva modulens Rust-källa i editorn
  (filträd, textredigerare, bygg och ladda om modulen med felrader tillbaka i
  editorn). Design görs när steg 1 är klart.

## Det som saknas i motorn (att avgöra)

Inte beslutat vad som måste in i 2.0: ljud, spelkontroller, ångra/gör om i
editorn, och annat som Ymer 1 inte har. Fas 0 listar vad som saknas; Johannes
väljer vad som hör till 2.0.

## Krav för att kunna porta ett stort spel (från Askr-analysen)

Underlag: genomgång av Askr (multiplayer-roguelike, ca 9 900 rader spelkod, 11 400 rader tester,
relay och kontoserver) mot `abi.md` och koden på `ymer-2` (2026-12-07). Detaljerna och portens
etapper står i Askrs `docs/ymer-2-migration.md`. Listan nedan är allmän: ingenting i den är
specifikt för Askr, och varje punkt hade behövts av vilket spel av den storleken som helst.
Timmarna är mina, omätta och ligger i samma osäkerhetsklass som planens övriga (räkna med
±50 %). Prioriteter:

- **P0** blockerar varje spelbar port (ett rum, en spelare som rör sig, bild på skärmen).
- **P1** behövs innan spelet kan nå funktionsparitet med Ymer 1 (strid, flerspelare, konton, mods).
- **P2** behövs för spelets visuella och ljudmässiga mål men inte för paritet.

Inga av punkterna ändrar `ymer_abi_version`: de är additiva (nya imports, nya motorkomponenter
sist i tabellen, nya valfria fält i `game.ron` med standardvärden), som lagringen var.

### P0 (ca 28 h)

| # | Förmåga | Förslag (form, i `abi.md`s stil) | h |
|---|---|---|---|
| E-1 | Sprite med textur från modulen | Idag lämnas `Sprite.texture` oförändrad vid skrivning och är tom vid spawn, så en modul kan inte välja bild. Import `texture_id(name_ptr, name_len) -> u32` (0 = vit ruta, annars ett stabilt handtag; namn slås upp i spelets `AssetSource` med mods ovanpå, laddas vid första användning) och en ny motorkomponent `SpriteTexture { texture_id: u32 }` sist i tabellen (`Sprite` behåller sin layout, så ingen version höjs). Scener fortsätter att lagra namnet. **Levererad 2026-12-09** (se ledgern). | 6 |
| E-2 | Filåtkomst för moduler | `abi.md` har ingen import för att läsa spelets eller modens filer, trots att mods är datapaket. `asset_read(path_ptr, path_len, out_ptr, out_cap) -> i32` (samma returkoder som `storage_read`: storlek, `-1` saknas, `-2` för liten, `-3` ogiltig sökväg), `asset_exists(path_ptr, path_len) -> i32` och `asset_list(prefix_ptr, prefix_len, out_ptr, out_cap) -> i32` (nollseparerade namn, sorterade). Går genom `OverlayAssets`, så en mod som skuggar en fil syns. Samma sökvägsregler som lagringsnycklarna (inga `..`, `\`, `:`), gränser och bränslekostnad per byte. **Levererad 2026-12-09** (se ledgern). | 6 |
| E-3 | Kamera som motorkomponent | `Camera` (`orthographic`, `ortho_height`, `fov_y_radians`, `z_near`, `z_far`) som motorkolumn (nytt index sist) och spawn-komponent, så att en modul kan flytta och zooma den via `Transform`. Kameran får finnas i scenen (finns redan i scenformatet). Första kameran gäller, som idag; `Camera.priority: i32` läggs till. **Levererad 2026-12-09** (se ledgern). | 4 |
| E-4 | Presentation i `game.ron` | Valfria fält med standardvärden: `window: (title, width, height, resizable)`, `texture_filter: Linear|Nearest` (pixelart), `clear_color`, `ui_font: Option<String>` (sökväg i spelpaketet; modulens UI behöver ett typsnitt med spelets tecken, till exempel å, ä, ö). `GameManifest.format` förblir 1; okända fält är fel som idag. **Levererad 2026-12-09** (se ledgern). | 6 |
| E-5 | Headless bild av hela bildrutan | `GameRuntime::render_image(width, height) -> RgbaImage`: världens `RenderList` med `ymer-render-soft` plus modulens UI-träd ritat med `ymer-ui`s mjukvarurenderare, utan fönster och GPU. Behövs för att varje etapp ska kunna ha en testbar utgång och en bild att visa. **Levererad 2026-12-09** (se ledgern). | 6 |

### P1 (ca 112 h, utöver webben nedan)

| # | Förmåga | Förslag | h |
|---|---|---|---|
| E-6 | Flera frågor i ett system | Ett system får idag en enda radmängd (entiteter med alla kolumner). Spelregler som rör två sorters objekt (rör sig mot närmaste X, skadar närmaste Y) tvingas då gå via modulens egna statiska tillstånd mellan systemen. Utöka `systems[]` i `Description` med `queries: [{ name, reads, writes }]`: input blobben får en radmängd per fråga i deklarationsordning, utdata likaså. Gamla `reads`/`writes` blir fråga 0 (additivt). Skrivning till rader i en annan fråga än den egna är tillåten (en entitet i högst en fråga som skriver samma kolumn: annars fel som namnger systemet). | 14 |
| E-7 | Filter och markörkomponenter | `with`, `without` (och valfri kolumn) per fråga, så att tomma markörkomponenter (noll fält) går att deklarera och användas. Idag är bara "har alla kolumner" möjligt. | 6 |
| E-8 | Spawn-handtag | Kommandot `spawn` ger modulen aldrig tillbaka ett entitets-id. `spawn` får ett valfritt `token: u32` och nästa bildrutas rows-blob (eller en `ymer_spawned(token, entity)`-callback) rapporterar vilket id token fick. Behövs för att kunna avlasta det man skapade. | 4 |
| E-9 | Hierarki och entitetsreferenser | Motorkomponenten `Parent` (entitetsreferens) i tabellen, `despawn` av en förälder tar barnen, spawn med förälder. Nytt fälttyp `entity` (4 byte) som scener och `load_scene` ommappar vid laddning. Behövs för lagerklädda figurer (en bild per utrustningsdel) och för referenser mellan spelobjekt. | 8 |
| E-10 | Scenstyrning från modulen | De uppskjutna `scene_load(path_ptr, path_len) -> i32` (byter scen vid slutet av bildrutan), `scene_save(path_ptr, path_len) -> i32` (via `GameRuntime::save_scene`, till lagringen eller en mapp som spelet äger), `scene_spawn(path_ptr, path_len, parent) -> u32` (instansierar en scen/prefab under en förälder) och `scene_current(out_ptr, out_cap) -> i32` (namnet på den laddade scenen). Gör varje nivå, meny och körning till en scen enligt Johannes beslut 8. **Levererad 2026-12-09** (se ledgern). | 10 |
| E-11 | Nätverks-importer | `net_connect(url_ptr, url_len) -> u32` (handtag, icke-blockerande), `net_state(h) -> u32` (0 ansluter, 1 öppen, 2 stängd, 3 fel), `net_send(h, ptr, len) -> i32` (binär ram), `net_recv(h, out_ptr, out_cap) -> i32` (nästa ram, `-1` ingen, `-2` för liten), `net_close(h)`. Gränser: ram 64 KiB, köer 256 ramar, högst 4 handtag, bränsle per byte. Native över `ymer-net`; testbar bakom en `NetBackend`-trait med en minnesimplementation (loopback) så att flerspelare kan testas headless. Spelet anger tillåtna scheman i `game.ron` (`net: ["ws", "wss"]`). **Levererad 2026-12-09** (se ledgern). | 16 |
| E-12 | HTTP-importer | `http_start(method, url, headers_json, body) -> u32`, `http_poll(id, out_ptr, out_cap) -> i32` (status och kropp i en blob), `http_cancel(id)`. Över `ymer_net::http`. Samma gränser och schemalista som E-11. **Levererad 2026-12-09** (se ledgern). | 8 |
| E-13 | Textinmatning | Importen `text_input(out_ptr, out_cap) -> i32` (UTF-8-tecken skrivna sedan förra bildrutan), nya tangentkoder (Backspace, Tab, Delete, Home, End, F1 till F12 och numeriska tangenter; koder tilldelas sist) och UI-noden `text_field` (id, värde, platshållare, `password`) som rapporterar ändrat värde tillbaka som en händelse. **Levererad 2026-12-09** (se ledgern). | 8 |
| E-14 | Mus och pekare | `mouse_pressed(button)`, `mouse_wheel(out_ptr)`, `ui_has_pointer() -> u32` (pekaren är över en UI-nod som tar klick) och `screen_to_world(x, y, out_ptr)` via aktiv kamera. **Levererad 2026-12-09** (se ledgern). | 4 |
| E-15 | Fysik och kollision åt modulen | `Collider` och `RigidBody` som motorkolumner (nya index sist) plus frågor: `overlap_aabb(x, y, hx, hy, out_ptr, out_cap) -> i32` och `raycast(...)`. Gör att modulen kan lita på motorns svepta AABB i stället för egen kollision. Måste ha en rent funktionell variant som en modul kan anropa om och om igen med samma resultat (förutsägelse och omspelning i nätspel). **Levererad 2026-12-09** (se ledgern). | 10 |
| E-16 | Tilemap | Motorkomponent `TileLayer` (tileset-textur, cellstorlek, bredd, höjd, tile-index per cell, flaggor per tile, till exempel solid), ritas som en batch i stället för en entitet per ruta, och ger kollisionsfrågor (E-15). Host: `tilemap_set(entity, x, y, tile)` och `tilemap_fill(entity, ptr, len)`. Mäts mot en entitet per ruta (2 500 sprites) innan det byggs. **Mätt 2026-12-09: behövs inte än** (en entitet per ruta kostar ca 0,3 ms per bildruta och ett draw-anrop; se ledgern). | 12 |
| E-17 | Mods för moduler | `mods_list(out_ptr, out_cap) -> i32` (JSON: id, version, digest, aktiv), `mods_digest(out_ptr)` (SHA-256 över aktiva mods i en ordning som är oberoende av filsystemet, `ModPack::digest` finns) och `mods_set_enabled(id_ptr, id_len, on)` (gäller vid nästa laddning). Runnern behåller mapphantering och lagrar valet. **Levererad 2026-12-09** (se ledgern). | 8 |
| E-18 | Start-argument och tid | `launch_arg(key_ptr, key_len, out_ptr, out_cap) -> i32` (kommandorad `--nyckel värde` och webbadressens `?nyckel=värde`), `unix_seconds() -> u64` (väggklocka, till skillnad från `time_seconds`) och `platform() -> u32` (native eller webb). **Levererad 2026-12-09** (se ledgern). | 4 |

### P1 för webben (ca 30 h)

| # | Förmåga | Förslag | h |
|---|---|---|---|
| E-19 | Moduler och runtime i webbläsaren | `engine::Guest` får en andra implementation, `wasmi` (ren Rust, kompilerar själv till wasm), så att runtimen kan byggas för `wasm32` och köra modulen utan JS-brygga. Webb-runnern ger canvas, `MemoryStorage` ersatt av localStorage eller IndexedDB, nätimporterna (E-11, E-12) över webbläsarens WebSocket och `fetch` (`ymer-net` har redan båda), och uppladdning av mods som `.pak`. Hör ihop med öppna fråga 4 och 5; är webben inte ett krav faller punkten. | 30 |

### P2 (ca 80 h)

| # | Förmåga | Förslag | h |
|---|---|---|---|
| E-20 | Ljud | `audio_load(path) -> u32`, `audio_play(handle, volume, pan, looping) -> u32`, `audio_stop(voice)`, `audio_set_bus_volume(bus, v)`, musik med övertoning; inget finns i motorn idag. Native (cpal eller rodio), webben via WebAudio. Headless: en tyst backend som loggar anrop så att tester kan kontrollera dem. | 16 |
| E-21 | 2D-ljus, skuggor och efterbehandling | Komponenter `Light2D` (punktljus: färg, radie, intensitet, flimmer), `Occluder2D`, `Shadow2D` (mjuk markskugga under en sprite), global omgivningsfärg och vinjett. Ljus är en effekt i renderaren, inte inbakad i texturer. Båda backends (wgpu och soft). | 24 |
| E-22 | Fast tidssteg | System markerade `fixed: true` körs 0..n gånger per bildruta med ett fast `dt` (valbart i `game.ron`), för förutsägelse och omspelning i nätspel och för reproducerbara tester. | 6 |
| E-23 | Fler sprite- och UI-egenskaper | Motorkolumner för `SpriteAnimation` och en `Visibility`-flagga, `Sprite.pivot`, tint; UI: hover-id (`hover` i indata), textbrytning, rullande paneler och verktygstips. | 10 |
| E-24 | Variabel data i komponenter | Fälttyperna `bytes` och `string` (längdprefix, högst en gräns i schemat) som scener och editor kan lagra, så att ett spelobjekts egna listor inte måste ligga i modulens osparade minne. | 8 |
| E-25 | Editor: tilemapp och prefabs | Målarverktyg för `TileLayer`, instansiering av prefabs/scener (E-10) i vyn och inspektör för array- och entitetsfält. Rumsredigerare utanför Ymer kan ersättas först när detta finns. | 14 |
| E-29 | Editor: live-vy under Play | Entitetslista över den körande världen (inte scenen), klick i vyn väljer entitet, skrivskyddad inspektör som uppdateras varje bildruta, paus och stega en bildruta, filter på komponent. Behövs eftersom Askrs modul spawnar nästan allt (rum, tiles, monster) och scenen bara har `Run` och kameran. Ingen skrivning tillbaka till scenen. Beslutat av Johannes 2026-12-10; placerad före Askr E5 (ruling: UI-arbetet i E5 behöver den för felsökning). **Levererad 2026-12-10** (se ledgern). | 8 |
| E-30 | UI-trädet som entitet | Ett UI-träd hör till en entitet: motorkomponenten `Ui` (källa: en tillgångsfil `ui/hud.ui` eller ett träd som modulen skriver, plus `visible`, `layer`, `anchor`). Hela trädet är en entitet, inte en entitet per nod, så entitetsantalet och frågekostnaden påverkas inte. En skärm eller ett fönster (HUD, väska, handlare, meny) är en egen entitet som kan ligga i en scen, visas i hierarkin och E-26, slås av och på och spawnas och raderas av modulen. Modulens nuvarande `ymer_ui`-träd (omedelbart läge) bevaras för dynamiskt innehåll: en entitet med `Ui` utan fil får sitt träd från modulens UI-system. Beslutat av Johannes 2026-12-10; före Askr E5. **Levererad 2026-12-11** (se ledgern). | 10 |
| E-31 | Editor: UI-redigerare | Visuell redigerare för `.ui`-filer (E-30) i editorn: träd av noder i en lista, egenskaper per nod i inspektören, förhandsvisning med samma renderare som spelet (`render_frame`), dra för att flytta eller ändra storlek, nio-delsbilder och ikoner ur spelets tillgångar, ångra och gör om, spara till `ui/*.ui`. Beslutat av Johannes 2026-12-10; ingår inte i E-27 och krävs inte för Askr E5 (E5 kan skriva `.ui`-filer för hand). | 16 |
| E-32 | Osjusterade 2D-sprites | Motorns renderare lägger standardsolen (Lambert, `ymer-gfx` `light_dir`) på platta sprites och mörkar all 2D-grafik till ca 55 %. Fynd i Askr G1. Alternativ: `Sprite`-flagga `unlit` (standard för ortografisk kamera) eller 2D-ljus som komponent. Askr-grafikreglerna säger att ljus och skuggor är spelets effekter och inte inbakade i tiles, så grafiken ska inte ljusas upp för hand. Hör ihop med G1. **Levererad 2026-12-11** (se ledgern). | 4 |
| E-33 | Frågor per arketyp | Frågor ska inte skanna alla entiteter: motorn håller index per komponentmängd (bevys arketyper) och `query` besöker bara de arketyper som matchar, så en fråga kostar efter antalet träffar och inte efter världens storlek. Mätt i Askr E4b: 29 frågor över 2 771 entiteter ger 1,63 ms per bildruta, väntat över 2,5 ms när E5 lägger till HUD. ABI:t oförändrat (samma frågor, samma ordning, samma resultat). Förutsättning för Askr E5; ersätter inte E-16 (tilemap). Tillagd av Claude 2026-12-11. **Levererad 2026-12-11** (se ledgern). | 8 |
| E-34 | Pixelperfekt kameraläge | Ortografisk kamera med `pixels_per_unit` (heltalsskala): världsenheter mappas till ett helt antal skärmpixlar, kameran snappar till pixelrutnätet och fönstret skalas med heltal (eller svarta kanter) så att sprites aldrig ritas på halva pixlar. Samma beteende i wgpu- och mjukvarurenderaren. Additivt ABI-fält på `Camera` (`ymer_abi_version` stannar 1). Kräv av Askr (64 px per ruta, fönster ≠ 1280×720). Tillagd av Claude 2026-12-19; utökad samma dag med `scale_mode` (heltal/anpassa) på Johannes begäran. **Levererad 2026-12-19** (se ledgern). | 8 |
| E-35 | Plattformsvarianter av grafik (3DS m.fl.) | Samma spel ska se bra ut på 3DS (övre skärmen 400×240, undre 320×240, ca 6 MB texturminne, texturer högst 1024×1024 och i tvåpotensstorlek i backend). Motorn får ett tillgångslager per plattform: `AssetSource` slår upp `platform/<namn>/<sökväg>` före `<sökväg>` (namnet ur `platform()`, E-18), så ett spel kan leverera mindre bilder (beslutat 2026-12-19: 20 px per ruta i stället för 64, vyn 20 × 12 rutor på 400×240, nästan samma synfält som PC) med samma namn; kameran och UI-måtten kommer från data per plattform (`game.ron`: `platforms: { "3ds": (view_cells: 12.0, ui_scale: ...) }`). 3DS-backenden kontrollerar texturstorlekar vid laddning (tydligt fel i stället för krasch) och får unlit-sprites (som E-32). Två skärmar (beslutat 2026-12-19): världen och HUD ritas på övre skärmen (400×240); väska, handlare och menyer (`Ui`-entiteter, E-30) ritas på undre skärmen (320×240) via ett `screen`-fält på `Ui` (0 = huvud, 1 = andra; plattformar med en skärm lägger skärm 1 som överlägg), med tryckskärmen som pekare (`mouse`, E-14). Askr levererar `assets/platform/3ds/art/` (20 px, nedskalad ur 64 px-originalen och efterputsad för hand; UI-bilderna halveras till ca 24 px-slots och 16 px-ikoner, och väskan/handlaren får en egen 320×240-layout vars mått räknas ur skärmens storlek) som grafikspår G4. Tillagd av Claude 2026-12-19. | 14 |
| E-26 | Fönster och app | `quit()`, `set_window_title`, helskärm. | 2 |
| E-27 | Mods med kod (flera moduler) | Johannes: mods ska kunna innehålla kod och logik. `mod.json` får `module` (wasm-fil i modet) och `components`-prefix. Runtimen laddar spelets modul först och därefter modens moduler, var och en i sin egen sandlåda (eget minne, bränsle och gränser). Komponenter namnrymds per modul (`<mod-id>/<Namn>`), en mod kan läsa spelets komponenter bara om spelet deklarerar dem som `public` i `ymer_describe`. System körs i ordning spel, sedan mods i id-ordning, och ordningen är dokumenterad och testad. Skyddade filer och `game`/`ymer`-kontroller gäller som förut; digesten av modens modul ingår i mod-digesten (nätanslutning jämför). En trasig eller för långsam moduls fel stänger av just den modulen med ett tydligt fel och påverkar inte spelet. Editorn visar modens system i Code-sektionen. **Levererad 2026-12-07** (runtime, mod-format, guest-hjälpare, exempel `examples/bob-mod`; se ledgern). Kvar: Code-sektionen i editorn, `components`-prefix i `mod.json` (namnrymden är alltid mod-id), UI från modmoduler. | 24 |

### Summering

| Prioritet | Timmar |
|---|---|
| P0 | 28 |
| P1 (utan webb) | 112 |
| P1 webb | 30 |
| P2 | 80 |
| **Totalt** | **ca 250** |

Ett första spelbart rum (en spelare som rör sig i ett rum, med bild) kräver bara P0. Det som
behövs inför varje etapp av en port står i portplanen; ordningen i motorn bör följa den, inte
tabellen ovan.

Det här är inte beslutat: vilka av punkterna som hör till 2.0 och vilka som blir 2.1 avgör
Johannes (jämför "Det som saknas i motorn" och öppna fråga 7).

## Öppna frågor till Johannes

1. (Delvis besvarad: 2.0 för att många stora ändringar bryter kompatibiliteten mellan 1.0 och 2.0.) Vad räknar du som misslyckande?
2. Ska Askr stanna på Ymer 1 (grenen `ymer-1`) tills det migreras i en egen plan
   efter 2.0?
3. Ska `mod.json` få fälten `game` och `ymer` (mitt förslag)?
4. En wasm-motor (`wasmi`) överallt, eller `wasmtime` på desktop och `wasmi` på
   övriga plattformar?
5. Måste 2.0-spel köra på webben eller 3DS, eller bara desktop?
6. Vilka tre funktioner ska den nya editorn kunna först?
6b. (Besvarat: ja, mods kan innehålla kod och logik. Kvar att avgöra: före eller efter Askr-portningen. Mitt förslag: designen och körningen av flera moduler görs nu i 2.0, så att Askr kan använda den i sin modsteg E8.)
7. Vilka av ljud, spelkontroller och ångra/gör om måste in i 2.0?
8. Vad menade du med "osv" i listan över scener?
9. Ska `game.ron` heta så och ha de fälten?

## Risker

- UI och nät över wasm-gränsen är nya gränssnitt. De kan växa.
- Prestanda över gränsen är ännu inte mätt.
- Ett referensspel är litet och visar inte alla problem ett stort spel får.

## Progress ledger

Det som finns på grenen `ymer-2` (en rad per levererad sak, commit-hash först; skrivet 2026-12-07).

- `e177458` Plan för 2.0 och `CLAUDE.md` med testreglerna.
- `29ed09c` Steg 1: QuickJS, TypeScript, gamla editorn och spelmappen borttagna.
- `af9a031` Modul-ABI v1 (utkast), `docs/abi.md`.
- `0229a11` Feature `guest` i `ymer-core`: gästhjälpkod för modulerna.
- `00c4d90` `ymer-scene`: dynamiska komponenttyper som registreras vid körning.
- `33e003b` `UiDocument` och `UiEvents` flyttade från `ymer-core` till `ymer-runtime`.
- `e720922` `GameManifest` (`game.ron`).
- `cf06424` `ymer-script`: modulladdare (wasmtime, bränslegräns, rows-hjälpare).
- `08bcfa6` `ymer-editor`: `Project` (`project.ymer`), `game_manifest`, CLI `new` och `init`.
- `ab73aef` Export: `game.pak`, wasm-bygge och utgåvelayout.
- `26a3ea8` `GameRuntime`: headless körning av spelmoduler.
- `c30a61a` Referensprojektet `examples/sandbox` och e2e-test mot riktig wasm32.
- `cbdf0eb` Runnern `ymer-runner` och `App::with_game`; `games/` borttagen.
- `03aeca6` Editorn: GUI-skiss med `EditorState` och PNG-renderare.
- `2495796` ABI-värdimporter: tid, delta, slump, tangentbord och mus.
- `7bad651` README och `docs/` skrivna om på engelska för 2.0.
- `a220332`, `28e28ef`, `53083d1` Komponenten `Script` och TypeScript-generatorn borta; CI, licenser och kommentarer städade.
- `c86e2cb` Editorn: mjukvarurenderad vy samt Play, Stop och Export i GUI.
- `c3836b9` ABI: motorkomponenter (`Transform`, `Sprite`) som systemkolumner och spawn-komponenter.
- `d16f15f`, `190cfd7`, `27ed18a` Mods som lager över spelets filer (`game`- och `ymer`-fält, skyddade filer); launcher, inställningar och webbmods borttagna; `docs/mods.md`.
- `fb8846a` Editorn: redigera scener med ångra/gör om, entitetsoperationer, spara och val i vyn.
- `ea23a11`, `2afa03b` UI över modulgränsen (`ymer_ui`, JSON-träd, klick tillbaka); `Time` stegas av `step`; dubbel tidssteg i Play fixat.
- `2b21ada` Editorn: kod kopplad till objekt (modulschema, lägg till och ta bort komponenter, Code-sektion).
- `8103a01` Planen: kod till objekt i editorn.
- `7b3f290` `ymer-ui`: text och markör vertikalt centrerade i textfält.
- `d05690b` ABI: lagring (`storage_read`, `storage_write`, `storage_remove`), `Storage` med `FileStorage` och `MemoryStorage`, gästhjälpare.
- `95f3556` Editorn: källmodell, Rust-markering och byggkörare för kodeditorn.
- `989a212` `GameRuntime::save_scene` och `load_scene`.
- `792f416` Headless rökprov av runnerns väg (spelmapp, mod som skuggar en scen, 120 bildrutor); `FileStorage` skapar sin mapp först vid första skrivningen.
- `68ad2fb` Vyns storlek (`viewport`) når spelvyn genom konsolen och `wrap_view`; testad.
- `63240cd`, `646bbd7` Editorn: Code-läge med textredigerare, Problems-panel, bygg, hopp från system och mallar.
- Granskningen av hela grenen (en opus-granskare) och ett fixpass (2026-12-07): `161dee5` scenfel i stället för panik vid saknad förälder, `966f763` gränser och bränsle för lagring och logg, `8a4ca69` minnes-, tabell- och instansgränser, `918ba98` UI-tal kontrolleras, `bfd0a2e` saknad `default` fylls med nollor, `d87823c` Play/Reload/Export sparar osparad källkod, `536b857` modulens sökväg tas från cargos artefakt, `2b7f236`, `30b8bdc`, `a4a7845`, `1040637`, `f9230d8` mindre editorfixar, `9d5f580` `cargo fmt` och wasm32 i CI.
- E-27 (2026-12-07) Mods med kod: `ModManifest.module` (valideras, måste finnas i paketet; digesten täcker modulens bytes), `Description` `public` per komponent, `GameRuntime::load_with_mods`/`load_mods`/`mod_status` (en sandlåda per modmodul, komponenter som `<mod-id>/<Namn>`, spelets `public`-komponenter som `game:<Namn>`, ordning spel och därefter mods i id-ordning, trasig modul stängs av med tydligt fel, modlagring under `mod.<id>.`), runnern kopplad via `apply_mods_packs`, guest `public`/`game_component`, exemplet `examples/bob-mod` med e2e-test (`#[ignore]`, wasm32) och `docs/mods.md` "Mods with code". Commits: se `git log --grep "mods with code\|E-27"`.
- E-6 (2026-12-09) Flera frågor per system: `queries: [{ name, reads, writes }]` i `systems[]` (gamla `reads`/`writes` är fråga 0, båda formerna samtidigt är fel), en radmängd per fråga i input och output, fel som namnger systemet när en entitet finns i två frågor som skriver samma kolumn; stabila entitets-id:n (från 1, återanvänds aldrig, delas av alla moduler); guest `system_queries`/`Query`/`query_index`.
- E-7 (2026-12-09) Filter och markörer: `with`, `without` och `optional` (högst 32, närvaromask efter entitets-id:t, saknad kolumn skickas som nollor och skrivs aldrig) per fråga, markörkomponenter utan fält (0 byte; spawn, scener och `save_scene`), guest `Query::with/without/optional`, `Rows::has`, `ModuleBuilder::marker`.
- E-8 (2026-12-09) Spawn-handtag: kommandot kind 3 (`token`, sedan som kind 2) och den valfria exporten `ymer_spawned(token, entity)`, anropad i kommandoordning direkt efter systemets kommandon (före nästa system); guest `Rows::spawn_with_token`, `spawned`, `take_spawned`, och `declare_module!` exporterar `ymer_spawned`.
- E-9 (2026-12-09) Hierarki och entitetsreferenser: motorkomponenten `Parent` (index 2, sist; bevys `ChildOf`) som kolumn, filter och spawn-komponent, skrivning flyttar eller kopplar loss (0) med cykelkontroll, despawn tar barnen; fälttypen `entity` i `ymer-script`, `ymer-scene` (`DynamicValue::Entity`, scenens id ommappas av `spawn_into`/`load_scene`, `save_scene` skriver scen-id:n) och guest (`get_entity`/`set_entity`); editorn visar men redigerar inte entitetsfält (E-25). E2e för E-6 till E-9 mot riktig wasm32: `crates/ymer-runtime/tests/abi_probe_e2e.rs` med testmodulen `tests/fixtures/abi_probe`.
- E-4 (2026-12-09) Presentation i `game.ron`: valfria `window: (title, width, height, resizable)` (varje fält valfritt; tom titel är `name`; storlek > 0), `texture_filter: Linear|Nearest`, `clear_color` och `ui_font: Option<String>`; standardvärden skrivs inte tillbaka, okända fält är fel (`deny_unknown_fields`, även i `window`), `format` förblir 1; `GameManifest::new`, `window_title`; runnern via `AppConfig::for_game` (fönstrets titel/storlek/`resizable`, `Renderer::set_texture_filter`, renderlistans `clear_color`) och `presentation::ui_font_bytes` för modulens UI (saknad eller trasig fil loggas och ger motorns typsnitt). Doc: `docs/architecture.md`.
- E-5 (2026-12-09) Headless bild: `GameRuntime::render_image(width, height) -> image::RgbaImage` ritar `build_render_list` (första kameran) med `ymer-render-soft` och modulens UI-träd (layout i `ymer-ui`, skärmitems via samma `UiBackend` som fönstret, nu generisk över `Backend`) utan fönster och GPU; följer `clear_color`, `texture_filter` och `ui_font` (E-4); kör inga system och skapar inga UI-händelser, räknar bara om `GlobalTransform`. `ymer-render-soft` fick `TextureFilter` (`Nearest` standard, `Linear` bilinjärt i linjärt ljus med upprepning). `.glb` ritas inte headless (importen kräver wgpu). Doc: `docs/architecture.md`.
- E-3 (2026-12-09) Kamera som motorkomponent: `Camera` är motorkomponent 3 (`orthographic` bool, `ortho_height`, `fov_y_radians`, `z_near`, `z_far` f32, `priority` i32; 24 byte) som kolumn, skrivning och spawn-komponent (`0x8000_0003`); `Camera.priority` (scen: valfri, standard 0) väljer kameran som ritas (`build_render_list`: högst vinner, lika ger den första som förut); modulen panorerar via kamerans `Transform`. Inga värden valideras (som `Sprite`). Doc: `docs/abi.md` "Camera".
- E-2 (2026-12-09) Filåtkomst för moduler: importerna `asset_read` (storlek, `-1` saknas, `-2` för liten, `-3` ogiltig sökväg, `-4` över 64 MiB; `out_cap = 0` frågar om storleken), `asset_exists` (1/0/-3) och `asset_list` (strängprefix, tom = allt; sorterade NUL-avslutade namn) över spelets `AssetSource` med mods ovanpå (`GameRuntime::source()`, även för modmoduler); sökvägar relativa, 1 till 256 byte, inga tomma delar, `.`, `..`, `\`, `:` eller styrtecken (`ymer_script::valid_asset_path`), längd kontrolleras före kopiering, bränsle per byte; `HostApi::asset_read/asset_exists/asset_list`; guest `guest::assets::{read, read_to_string, exists, list}`. Doc: `docs/abi.md` "Game files".
- E-1 (2026-12-09) Sprite med textur från modulen: importen `texture_id(name_ptr, name_len) -> u32` (stabilt handtag från 1 per namn för hela körningen, delat av spelets och modernas moduler; 0 = vit ruta, även för saknad fil eller ogiltigt namn) och motorkomponent 4 `SpriteTexture { texture_id: u32 }`, en virtuell kolumn över `Sprite.texture` (läsning ger handtaget, även för scennamn, skrivning sätter namnet, 0 tömmer, okänt handtag är fel; vinner över en `Sprite`-skrivning i samma system; i spawn bara tillsammans med `Sprite`). `Sprite` behöll sin layout, inga versioner höjdes, scener lagrar namnet. Guest `guest::texture_id`. Doc: `docs/abi.md` "Sprite images".
- E-18 (2026-12-09) Start-argument och tid: importerna `launch_arg` (längd, `-1` saknas, `-2` för liten, `-3` ogiltig nyckel; nycklar 1 till 64 byte `A-Z a-z 0-9 _ - .`, inte först `-` eller `.`), `unix_seconds` (väggklockan, en gång per bildruta som övriga ögonblicksbilden) och `platform` (0 okänd, 1 native, 2 webb; `GameRuntime` svarar 1). Runnern tolkar `--nyckel värde`, `--nyckel=värde` och flaggor (`ymer_runtime::launch::parse_runner_args`; `--no-mods`/`--help` är runnerns egna), `LaunchArgs::from_query` för webbens `?nyckel=värde`, `GameRuntime::set_launch_args`; guest `launch_arg`, `unix_seconds`, `platform`/`Platform`. Doc: `docs/abi.md` "Launch arguments, wall clock and platform".
- E-14 (2026-12-09) Mus och pekare: importerna `mouse_pressed` (kant, samma koder som `mouse_down`), `mouse_wheel` (två `f32` i rader sedan förra bildrutan; `Input::add_wheel`/`wheel`, nollställs i `end_frame`; fönstret matar winits `MouseWheel`, pixlar räknas 40 per rad), `ui_has_pointer` (`DocumentFocus::pointer_over`, headless 0) och `screen_to_world(x, y, out_ptr) -> u32` (1 och tre `f32` där linjen genom pixeln möter z = 0, 0 utan kamera eller `Screen`) genom samma kameraval som ritningen (`ymer_runtime::active_camera`, som `build_render_list` nu använder), med kamerans `Transform`-kedja; guest `mouse_pressed`, `mouse_wheel`, `ui_has_pointer`, `screen_to_world`. Doc: `docs/abi.md` "Pointer in the world".
- E-13 (2026-12-09) Textinmatning: importen `text_input(out_ptr, out_cap) -> i32` (tecknen sedan förra bildrutan ur `Input::typed_text`, storleksfråga och `-2` som `storage_read`; tom medan ett UI-textfält har tangentbordet), tangentkoderna 55 till 81 (`Backspace`, `Tab`, `Delete`, `Home`, `End`, `F1` till `F12`, `Numpad0` till `Numpad9`) och UI-noden `text_field` (`id` krävs, `value`, `placeholder`, `password`; byggd på `ymer-ui`s `TextInput`) vars ändringar (`Events::texts`, senaste värdet per id) kommer tillbaka sist i UI-indatat (`u32 change_count`, sedan id och värde; additivt, `UiInput::changed`); `GameRuntime::queue_ui_change`/`pending_ui_changes`; guest `text_input`, `UiNode::text_field(..).placeholder(..).password(..)`, `UiCtx::changed`/`changes`. Doc: `docs/abi.md` "UI export", "Key codes".
- E-10 (2026-12-09) Scenstyrning från modulen: importerna `scene_load` (i slutet av bildrutan via `load_scene` med återställning; sista anropet vinner), `scene_save` (världen som RON till `storage:<nyckel>` i slutet av bildrutan, före ett byte), `scene_spawn(path, parent) -> u32` (direkt efter systemets kommandon; rötterna under föräldern, första roten får ett id som reserveras vid anropet; `AbiIds`-räknaren delas med värden) och `scene_current`; sökvägen är en spelfil eller `storage:<nyckel>` (`ymer_script::ScenePath`), filen läses och tolkas vid anropet (`-1`, `-3`, `-5`, `-6`), fel vid tillämpningen loggas i konsolen och stoppar inte spelet; `GameRuntime::current_scene`; guest `guest::scene::{load, save, spawn, current}`. E2e mot riktig wasm32 för E-10, E-13, E-14 och E-18: `abi_probe` fick systemet `abi` och testet `new_host_imports_work_in_real_wasm`. Doc: `docs/abi.md` "Scenes".
- E-11, E-12 (2026-12-09) Nät för spelmodulen: importerna `net_connect`, `net_state`, `net_send`, `net_recv`, `net_close`, `http_start` (metod, adress, huvuden som JSON-objekt med strängar, kropp; åtta parametrar), `http_poll` (blob: `u32` status och kroppen) och `http_cancel` (`69d65bc`); `game.ron` fick `net: [...]` med `ws`, `wss`, `http`, `https`, en gemensam lista för båda (planens "samma schemalista"); utan fältet inget nät (`d1620c3`); `ymer_runtime::net` med `NetHub` (högst 4 handtag och 4 förfrågningar, ram och kropp 64 KiB, köer 256 ramar per riktning, svar 1 MiB, id:n återanvänds aldrig, pumpas i början och slutet av varje bildruta), `NetBackend` med `NativeNet` (över `ymer-net`, standard) och `LoopbackNet` (testet är servern: `listen`, `accept`, `LoopbackPeer`, `serve_http`), `GameRuntime::set_net_backend`; modmoduler har inget nät (`09a3101`). Koder: -1 ingen ram eller väntar, -2 för litet, -3 okänt handtag, -4 för stor, -5 kön full, -6 inte öppen, -7 förfrågan misslyckades. Doc: `docs/abi.md` "Network", `docs/architecture.md` "Network". Guest `guest::net::{connect, state, send, recv, close}` och `guest::http::{start, poll, cancel}` med testvärd (`bfa8eb1`). E2e mot riktig wasm32 över `LoopbackNet`: `abi_probe` fick systemet `net` (bara med startargumentet `net_url`) och testet `frames_and_an_http_round_trip_over_the_loopback_in_real_wasm` (`b13bbd1`).
- E-17 (2026-12-09) Mods för moduler: importerna `mods_list(out_ptr, out_cap) -> i32` (JSON-lista sorterad efter id med `id`, `version`, `digest` i hex, `active` = laddat nu och `enabled` = laddas nästa gång; storleksfråga och `-2` som `storage_read`), `mods_digest(out_ptr) -> u32` (32 byte SHA-256 över aktiva mods i id-ordning: id-längd som `u64`, id, `ModPack::digest`; oberoende av filsystemets ordning; returnerar antalet aktiva; inga mods ger SHA-256 av ingenting) och `mods_set_enabled(id, len, on) -> i32` (0 sparat, -1 okänt id, -3 ogiltigt id, -6 kan inte spara eller anroparen är en modmodul; gäller vid nästa start, digesten ändras inte) (`5572665`); `ymer_runtime::mods::{ModInfo, mods_digest, mods_list_json, ModChoices, MemoryModChoices, ModSettings, FileModChoices}`, `GameRuntime::set_mod_catalog`/`mod_catalog`/`set_mod_choices`, runnern `prepare_mods` som läser valet ur `saves/<spel>.mods.json` (`{"disabled": [...]}`; nya mods är på), hoppar över avstängda men listar dem (`8350d4c`); guest `guest::mods::{list, list_json, digest, set_enabled}` med egen liten JSON-läsare (`7e259ae`); e2e i riktig wasm32 (`57063cf`); doc `docs/abi.md` "Mods", `docs/mods.md` (`cc24fa4`).
- E-15 (2026-12-09) Fysik och kollision åt modulen: motorkomponenterna 5 `Collider` (`half_extents`, `offset` f32x3; 24 byte) och 6 `RigidBody` (`velocity` f32x3, `gravity_scale`, `grounded`; 20 byte), sist i tabellen, som kolumner, filter och spawn-komponenter (negativ eller icke-ändlig halv storlek är fel) (`3637a56`, `349702d`); importerna `overlap_aabb(x, y, hx, hy, out_ptr, out_cap) -> i32` (id:n stigande, så många som ryms, returnerar antalet träffar; att nudda räknas inte), `raycast(ox, oy, dx, dy, max, out_ptr) -> u32` (entitet, avstånd, punkt, normal; lådor som innehåller origo hoppas över) och `move_aabb(x, y, hx, hy, dx, dy, out_ptr) -> i32` (svept flytt mot statiska kolliderare, x sedan y, kant mot kant, kontaktbitar 1/2/4/8); ogiltiga argument ger -3/0 utan att nå värden, bränsle per kolliderare. Den rent funktionella varianten: alla tre är rena funktioner av en ögonblicksbild av kolliderarna (x/y, placerade via `Transform`-kedjan, sorterade efter entitets-id) som tas en gång i början av varje bildruta (`ymer_runtime::collision::CollisionWorld`, `GameRuntime::collision_world`, `entity_id`); determinismen är dokumenterad i `docs/abi.md` "Collision". `move_aabb` och motorns `step_physics` delar nu `ymer_core::physics::move_box` (`61a25b6`), som rättade två fel i den gamla fysiken: en snabb kropp kunde passera en tunn vägg, och en stoppad kropp blev stående där den var i stället för kant mot kant (glapp upp till en bildrutas rörelse). Guest `guest::physics::{overlap_aabb, raycast, move_aabb}` (`c87a696`); e2e i riktig wasm32 (`ce4dc6a`); doc `docs/abi.md` "Physics", "Collision", `docs/components.md` (`b7d4581`).
- E-16 (2026-12-22) `TileLayer` levererad för 3DS (P5): motorkomponent 8, ett rutnät på högst 512 rutor och 16 bilder som en entitet, alltid under spritesen; bara synliga rutor i ritlistan, grupperade per textur. Ingen kollision eller "solid"-flagga (Askr frågar sitt eget rutnät). Mätning: `docs/3ds-plan.md`, "P5, iteration 4". Ersätter beslutet nedan att inte bygga den.
- E-16 (2026-12-09) Tilemap: mätt först (`83efe0c`, `cargo test -p ymer-runtime --test tile_measure -- --ignored --nocapture`; dev-profilen med opt-level 1 för motorns crates, Xeon 2,3 GHz, median av 200): 2 500 rutor som en sprite-entitet var kostar `propagate_transforms` 135 µs och `build_render_list` 172 till 184 µs per bildruta, samma 2 500 ritobjekt byggda ur ett rutnät (den planerade batchen) 25 µs; skillnaden är ca 0,29 ms, 1,7 % av en bildruta i 60 fps. GPU:n ritar redan alla sprites med samma textur som ett instansierat draw-anrop (1 anrop i båda fallen), så batchen sparar inga draw-anrop. Med varje ruta som solid `Collider`: bildrutans kollisionsbild 180 µs (mot 2 µs utan), en `move_aabb` 7 till 8 µs. **Beslut:** `TileLayer` byggs inte nu. Kriteriet (satt före mätningen): bygg om en entitet per ruta kostar minst 1 ms mer per bildruta än batchen vid 2 500 rutor, eller ger fler draw-anrop; uppmätt ca 0,3 ms (ca 0,5 ms med alla rutor solida) och samma antal draw-anrop. Kostnaden växer linjärt: kartor över ca 10 000 rutor, eller 3DS och webben (E-19) med svagare processor, är skäl att mäta om. Spel bygger kartor som en entitet per ruta (scen eller `scene_spawn`) och kollision med `Collider` och E-15-frågorna.
- Editorn öppnar Askr (2026-12-09): modulens krate härleds ur `game.module` (`<dir>/build/<namn>.wasm` byggs i `<dir>`, annars i roten; `Project::module_crate_dir`, formatet oförändrat), Build och export kopierar `.wasm` till `game.module`, Code-sektionen visar den kratens `src/`; en `game.ron` i roten är mall för manifestet (`Project::export_manifest`, presentationsfälten behålls, namn, modul och startscen från `project.ymer`); Play laddar som runnern (projektets `mods/` via `apply_mods_packs` och `load_with_mods`), skickar tangenter (`KeyboardEvent.code`) till spelets `Input` med `end_frame` efter varje steg och visar spelets kamera; Code-sektionen matchar system med flera frågor (`with`, `without`, `optional`). Entitetsfält visas men redigeras fortfarande inte (E-25). Tester: `crates/ymer-editor/tests/askr_project.rs` (det mot riktiga Askr är `#[ignore]`). Commits: se `git log --grep "Askr"`.
- E-29 (2026-12-10) Editorn: live-vy under Play (`2a9e219`): hierarkin blir **Running world** med den körande världens entiteter (sorterade på bevys entitetsindex, `Name` eller `Entity <id>` och en kort komponentlista; resurser visas inte), sökruta (namn eller id), komponentfilter (del av namnet), antal och sidor om 100 rader i en rullbar lista; klick på en rad eller på en sprite i vyn väljer (plockning genom spelets kamera, närmast z vinner); inspektören visar motor- och modulkomponenter skrivskyddat, läser bara den valda entiteten varje bildruta och visar `(despawned)` när den försvunnit; Pause/Resume och Step (exakt en bildruta, hållna tangenter förblir hållna) i toppraden; pausat når klick i vyn inte spelet, körande behåller spelets UI sina klick. Ingen skrivning till scenen, ABI:t orört. Test: `crates/ymer-editor/tests/gui_live.rs` (10) och den ignorerade `askr_paused_in_play_lists_the_running_world_and_inspects_a_monster` (Askr med `--spawn`, bild `05-live.png`). Kvar: listan rullar inte till ett val gjort i vyn, modulens entitets-id visas inte, komponentfiltret är fritext.
- E-32 (2026-12-11) Osjusterade 2D-sprites: regeln följer listan i `RenderList`, inte en flagga: `sprite_items` och `ui_items` ritas utan ljus (texturens färg gånger `Sprite.color`), `items` (meshar, `.glb`) och `overlay_items` (gizmos) behåller solen. wgpu: fragmentingången `fs_unlit` i `mesh.wgsl` för sprite-pipelinen (`DepthMode::fragment_entry`; shadern valideras med naga i ett enhetstest utan GPU); `ymer-render-soft`: sprite-passet får inget ljus. Ingen ny API: `Sprite` och ABI oförändrade (`ymer_abi_version` 1). En `lit`-flagga per sprite lades inte till, eftersom solen på en kvadrat mot kameran bara ger en fast mörkning och 2D-ljus hör till E-21. Tester: `ymer-render-soft/tests/lighting.rs` (sprite ger exakt texelfärg, mesh skuggas fortfarande), `ymer-runtime/tests/render_image.rs` (känd texel och vit sprite kommer tillbaka exakt). Askrs startrum före/efter: `/tmp/e32/before.png`, `/tmp/e32/after.png` (Askr HEAD `53fc963`). Kvar: 3DS-backenden (`3ds/`, `ymer.v.pica`) ljussätter fortfarande sprites och UI per vertex. Doc: `docs/architecture.md`.
- E-33 (2026-12-11) Frågor per arketyp (`34f0b01`): varje modulkomponentnamn har en tom bevy-markör (`ymer::module::<Namn>`, `ymer_scene::markers`), så entiteter hamnar i arketyper efter sina modulkomponenter. Markörerna hålls i takt av krokar på `DynamicComponent` (insättning, ersättning, borttagning, despawn) och av registrets `write`/`insert_default`/`remove` på plats; den som ändrar namn på plats via `get_mut` anropar `ymer_scene::sync_module_markers`. Namn till id ligger i en tabell per `WorldId` utanför världen (en resurs är en entitet i bevy 0.19 och hade ändrat entitetsräkningen). `run_one` bygger varje fråga som en cachad `QueryState<Entity>` (`with`/`without` på markörer och motorkomponenter, bas `DynamicComponent` eller något ABI-synligt när frågan saknar krav) och sorterar träffarna på `Entity` som förut: samma rader, samma ordning, ABI oförändrat (`ymer_abi_version` 1). Mätt (dev-profilen, median per `step`): syntetiskt 3 000 entiteter, 30 frågor med 60 träffar per system 2,78 ms → 0,31 ms (`cargo test -p ymer-runtime --test query_measure -- --ignored --nocapture`); Askr E4b handlarens rum (2 771 entiteter) 2,10–2,23 ms → 0,54 ms, strid (2 493) 1,98–2,01 ms → 0,51–0,54 ms (hela `step`, inte bara frågorna). Askrs e2e e1, e2, e3, e4, e4b, g1 gröna. Tester: `ymer-scene/tests/module_markers.rs`, `ymer-runtime/tests/game_query_index.rs`. Doc: `docs/scene-format.md`.
- E-30 (2026-12-11) UI-trädet som entitet: motorkomponenten `Ui` (`ymer_core::Ui`, registrerad som `"Ui"` i scener) med `source` (sökväg till en `.ui`-fil, tom = modulens `ymer_ui`-träd), `visible`, `layer` (ritordning, lägre först, lika: entitetsordning) och `anchor` (ankaret för toppnoder utan eget). ABI: motorkomponent 7 `Ui` (16 byte: `source` som handtag från `texture_id`, `visible`, `layer` i32, `anchor` u32 0 till 8; spawn `0x8000_0007`), `ymer_abi_version` 1. `.ui`-filer är samma schema som `ymer_ui`-JSON men i RON (`parse_ui_file`, `docs/ui-format.md`), med samma gränser (1 MiB, 2000 noder, djup 24). Runtimen bygger ett dokument av de synliga skärmarnas toppnoder (`game_ui::compose_screens`); modulens träd hör till den första synliga skärmen utan fil, och utan sådana skärmar ritas det som förut. En trasig fil loggas en gång och hoppas över. Tester: `ymer-runtime --test game_ui_entity` (12), `ymer-script --test engine_components`.
- E-34 (2026-12-19) Pixelperfekt kameraläge: `Camera.pixels_per_unit` (u32, 0 = av, som förut) och `Camera.scale_mode` (u32: 0 heltal, 1 anpassa; scen: valfria, standard 0). Designvyn är `ortho_height * pixels_per_unit` px hög, bredden följer fönstret. Heltal: största N >= 1 där designhöjden ryms (960×540-design: 1x i 960×540 och 1280×720, 2x i 1920×1080, 4x i 3840×2160), lägre fönster får bråkskalan som ryms (2/3 i 640×360, ingen spelyta skärs bort); överblivna rader blir kanter i `clear_color`. Anpassa: bråkskalan som fyller höjden. Kameran snappas till hela skärmpixlar och fönstrets mitt läggs på en pixelgräns (även udda mått), så hela designpixlar hamnar på hela skärmpixlar i heltalsläget. `ymer_core::{PixelView, SCALE_INTEGER, SCALE_FIT}`, `Camera::pixel_view`, `Camera::view_projection`; `ymer_runtime::build_render_list_sized` (fönstret, `render_image`, editorns Play-vy) och `RenderList::scissor` (sax i wgpu, klippning i `ymer-render-soft`; UI:t ritas i hela fönstret); `screen_to_world` och editorns Play-plockning går genom samma vy. ABI: `Camera` 32 byte (24: `pixels_per_unit`, 28: `scale_mode`) för moduler med `"engine_revision": 1` i beskrivningen (gästkoden skriver det); utan nyckeln (alla äldre moduler) 24 byte som förut, och en radskrivning behåller pixelfälten. `ymer_abi_version` 1. Tester: `ymer-core --test pixel_camera`, `ymer-runtime --test pixel_camera` (bildjämförelse per texel), `ymer-runtime --test game_camera` (gammal/ny layout), `ymer-script --test engine_components`, `ymer-editor` lib `viewport::tests`. Doc: `docs/abi.md` "Camera", `docs/components.md`.

### Uppskjutet efter granskningen
- E-15/E-16/E-17 (2026-12-09): `Collider` saknar lager, mask och sensorflagga, så frågorna kan inte filtrera; frågorna går linjärt genom alla kolliderare (ca 7 µs för `move_aabb` vid 2 500); `GameRuntime::step` headless kör ingen fysik (bara fönstrets schema gör det); E-16-mätningen gjordes med dev-profilen (opt-level 1), inte release, och utan GPU; med `--no-mods` är modlistan tom och inget val sparas; modmoduler får inte slå på eller av mods.
- Nät (E-11/E-12): `project.ymer` har inget `net`, så editorns export skriver aldrig fältet; `wss`/`https` native kräver `ymer-net`s `tls`; ett native HTTP-svar läses helt före 1 MiB-kontrollen; webben (E-19) saknar `NetBackend`.
- `OverlayAssets` normaliserar inte `./` och `\` i sökvägar; lagringsnycklar på skiftlägesokänsliga filsystem och Windows-reserverade namn; blandade radslut skrivs om vid sparning; varje Play läcker en `DynamicType`; oanvänd `wasmtime-wasi` i `Cargo.toml`.
