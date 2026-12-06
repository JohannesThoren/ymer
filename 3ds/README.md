# Ymer på Nintendo 3DS

Motorns tredje renderarbackend, efter wgpu och mjukvarurasteriseraren.
Egen workspace, som `scripthost` — skrivbordsbygget ska inte behöva känna
till en tier 3-plattform.

## Vad som krävs

```sh
# devkitPro med 3DS-verktygen
brew install --cask devkitpro-pacman          # macOS
sudo dkp-pacman -S 3ds-dev                    # libctru, citro3d, picasso, 3dslink

# Rust-sidan
cargo install cargo-3ds
```

`rust-toolchain.toml` ber om nightly med `rust-src`; `armv6k-nintendo-3ds`
är tier 3, så std byggs ur källkoden med `-Z build-std`. Det sköts av
`.cargo/config.toml` och behöver inget av dig.

Samma fil pekar ut `DEVKITPRO=/opt/devkitpro`, för `citro3d-macros` läser
den variabeln med `env!` — vid kompilering, inte vid körning — och
devkitPro sätter den bara i skalprofilen. Ligger devkitPro någon
annanstans hos dig räcker det att exportera variabeln i skalet: ett värde
som redan finns vinner över filens.

## Bygga och köra

```sh
cd 3ds
cargo 3ds build --release        # ger ymer-3ds.3dsx
cargo 3ds run --release          # via 3dslink till en konsol i nätverket
```

För Citra/Azahar: öppna `target/armv6k-nintendo-3ds/release/ymer-3ds.3dsx`.

## Vad demon visar

Samma scen som skrivbordets `cargo run -p ymer-render-soft --example
topscreen`: rutig mark, sex kuber i en trappa, en list i skärmrymd.
Kameran svänger långsamt. START avslutar, L och R vrider skärmen ett
kvarts varv i taget.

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

## Vad som rättats genom att läsa citro3d

Fortfarande inte kompilerat — devkitPro är blockerat från miljön koden
skrevs i. Men källkoden till `citro3d-rs` går att läsa därifrån, och den
säger rakt ut saker som den här mappen hade fel om. Fem fel hittades så,
utan en konsol, och tre av dem hade gett en svart skärm:

- **Baksidesgallring var på.** citro3d startar med
  `GPU_CULL_BACK_CCW`. Motorn ritar med `cull_mode: None` och
  mjukvarurasteriseraren tar båda vridningarna, så marken — en enda quad
  — hade försvunnit här och bara här. Samma fel som rasteriseraren hade.
- **Djupet gick baklänges.** citro3d ställer in
  `C3D_DepthMap(true, -1.0, 0.0)` och `C3D_DepthTest(true, GPU_GREATER,
  GPU_WRITE_ALL)`. Hårdvaran vill alltså ha `z` i −1..0 med närplanet på
  −1, medan motorn projicerar 0..1 med närplanet på 0. Utan rättning
  ritas det som är längst bort över det som är närmast, och halva
  djupintervallet hamnar utanför. `ymer_pica::clip_correction` gör om
  det med `z' = z − w`, och den matematiken är testad på x86 — inklusive
  ett test som faller om *motorn* byter djupkonvention.
- **Gränssnittet hade aldrig ritats.** Den handbyggda ortomatrisen lät
  `z` vara 0, vilket med `GREATER` mot en buffert rensad till 0 betyder
  att inget fragment passerar. Inte skymt — borta.
  `ymer_pica::ui_camera` sätter `z` till −1.
- **En saknad textur tog ner programmet.** `Frame::draw_elements`
  panikar om kombinatorn läser en texturenhet som inte bundits den här
  framen. Backenden laddar nu en vit 8x8 själv, först av alla, och
  binder den när ett id inte finns.
- **`uv_transform` ignorerades.** Fältet finns i `DrawItem` sedan
  spritesheets kom till, och shadern skickade `inuv` rakt igenom. Varje
  sprite hade ritats med hela arket som textur — inte ett UV-fel att
  känna igen, bara fel bild.

Det som bekräftats mot källkoden: `Matrix4::from_rows` (tar
`[FVec4; 4]`), `draw_elements` (kräver `Vec<I, LinearAllocator>` och
returnerar `()`), `Info::add` (äger bufferten),
`TextureParameters::new_2d`, `Face: Default`, `ColorFormat::Rgba8`,
`texenv`-kedjan, `bind_vertex_uniform` och `set_cull_face`. Och en sak
som *inte* behövde fixas: alfablandning är redan uppsatt av
`C3D_Init`, med `GPU_SRC_ALPHA` / `GPU_ONE_MINUS_SRC_ALPHA`. Listen med
alfa 0.85 ska bli genomskinlig av sig själv.

## Oprövat

| Vad | Var | Varför osäkert |
|---|---|---|
| Skärmrotationen | `ymer_pica::quarter_turns` | Framebufferten är 240x400 och dess `(0, 0)` är skärmens fysiska nedre vänstra hörn — det står i citro3d. Hur det faller ut mot NDC gör det inte. Därför är varvet en parameter: **L och R stegar mellan de fyra under körning**, och det aktuella skrivs på undre skärmen. Skriv in rätt siffra som startvärde i `main.rs` när du sett vilken det är. |
| UV:ns v-riktning | `ymer_pica::tile_rgba8` | Ingen vändning görs. Kommer texturerna upp och ner är det raden som skriver `out[to..]` som ska läsa `height - 1 - y`. |
| Byteordningen ABGR | samma funktion | Dokumentationen säger `Rgba8`; hårdvaran lagrar ABGR. Är rött och blått utbytta är det de fyra raderna. |

Och shadern i `assets/ymer.v.pica` är skriven men aldrig assemblerad.
`picasso` är noggrann med swizzles och registerbredder, så räkna med ett
par rättningar där första gången — de tre nya UV-raderna är de färskaste
och därmed de mest misstänkta.

## När det inte startar

`Console::new` på undre skärmen är kvar med flit: `println!` hamnar där.
Går GPU-starten fel skrivs felet ut och programmet väntar på START i
stället för att stänga sig, så meddelandet hinner läsas.
