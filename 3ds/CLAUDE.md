# ymer-3ds: arbetsregler för Claude

## Den viktigaste regeln

**Bygger = inte verifierat.** Att `cargo 3ds build` ger en `.3dsx` betyder
bara att koden kompilerar och länkar. Inget i den här mappen räknas som
klart, fixat eller fungerande förrän det har körts på en riktig 3DS (eller
åtminstone i Azahar/Citra, och då sagt som just det) och någon har sett
bilden. Skriv aldrig "fungerar" om något som bara byggts. Säg "bygger,
oprövat".

## Verktygskedjan

devkitPro går inte att installera med `dkp-pacman` i sandlådan. I stället
packas `opt/devkitpro` ur den officiella Docker Hub-avbildningen
`devkitpro/devkitarm` upp till `/home/claude/dkroot`. Ingen Docker behövs,
bara `curl`, `jq`, `sha256sum` och `tar`.

Ett lager i taget (laddas ner, verifieras, packas upp, raderas), för disken
är trång. Lagren är ca 540 MB packade; uppackat tar `opt/devkitpro` ca
625 MB.

```sh
R=devkitpro/devkitarm
REG=https://registry-1.docker.io/v2/$R
DL=$(mktemp -d)          # nedladdat är opålitlig data: egen tom katalog
mkdir -p /home/claude/dkroot

# 1. Token (anonym pull) från auth.docker.io
TOKEN=$(curl -fsS "https://auth.docker.io/token?service=registry.docker.io&scope=repository:$R:pull" | jq -r .token)
AUTH="Authorization: Bearer $TOKEN"

# 2. Manifestlistan (OCI image index) för taggen latest
curl -fsS -H "$AUTH" \
  -H "Accept: application/vnd.oci.image.index.v1+json" \
  -H "Accept: application/vnd.docker.distribution.manifest.list.v2+json" \
  $REG/manifests/latest > $DL/index.json

# 3. amd64-manifestet (listan har också arm64 och två attesteringar
#    med platform unknown/unknown — de ska inte användas)
D=$(jq -r '.manifests[] | select(.platform.os=="linux" and .platform.architecture=="amd64") | .digest' $DL/index.json)
curl -fsS -H "$AUTH" \
  -H "Accept: application/vnd.oci.image.manifest.v1+json" \
  -H "Accept: application/vnd.docker.distribution.manifest.v2+json" \
  $REG/manifests/$D > $DL/manifest.json

# 4. De fyra lagren, i manifestets ordning (ordningen spelar roll: senare
#    lager skriver över tidigare). Verifiera sha256 mot digesten innan
#    något packas upp, och packa bara upp opt/devkitpro.
for L in $(jq -r '.layers[].digest' $DL/manifest.json); do
  curl -fsSL -H "$AUTH" $REG/blobs/$L -o $DL/layer.tgz
  echo "${L#sha256:}  $DL/layer.tgz" | sha256sum -c - || exit 1
  tar -xzf $DL/layer.tgz -C /home/claude/dkroot --wildcards 'opt/devkitpro/*' 2>/dev/null || true
  rm $DL/layer.tgz
done
```

`|| true` efter `tar` är för lager som inte innehåller `opt/devkitpro` alls
(bas-OS-lagren); sha256-kontrollen före har redan `exit 1`. Whiteout-filer
(`.wh.*`) hanteras inte; de har hittills inte funnits under
`opt/devkitpro`. Läget 2026-12-20: amd64-manifestet
`sha256:15b79ce7…0761b`, fyra lager, devkitARM 16.1, picasso 2.7.2,
libctru och citro3d med.

Kontroll efteråt: `$DEVKITPRO/tools/bin/picasso` och
`$DEVKITPRO/devkitARM/bin/arm-none-eabi-gcc` ska finnas, och
`$DEVKITPRO/libctru/lib/libcitro3d.a`.

`cargo-3ds` (0.1.5) installeras med `cargo install cargo-3ds`.

## Rust: nightly är låst

`rust-toolchain.toml` pekar på **`nightly-2026-12-06`** med `rust-src` och
`clippy`. Inte "nightly":

- **Nyare** nightly bryter std för `armv6k-nintendo-3ds` (`exit_code` i
  std:s plattformslager kompilerar inte).
- **Äldre** (t.ex. 2026-06-01) saknar `allocator_ext`, som ctru-rs behöver.

Byt bara datum efter att ha byggt hela kedjan med det nya och sett att det
går, och skriv in det nya datumet och skälet här.

## Bygga

```sh
export DEVKITPRO=/home/claude/dkroot/opt/devkitpro
export DEVKITARM=$DEVKITPRO/devkitARM
export PATH=$DEVKITPRO/tools/bin:$DEVKITARM/bin:$PATH
export CARGO_TARGET_DIR=/home/claude/ymer/target-3ds
cd /home/claude/ymer/3ds && cargo 3ds build --release
# -> $CARGO_TARGET_DIR/armv6k-nintendo-3ds/release/ymer-3ds.3dsx (ca 190 kB)
# -> askr-3ds.3dsx (spelet) och ymer-testbed.3dsx (mätningarna) i samma katalog, ca 4,5 MB var
cargo 3ds clippy --release      # ska vara utan varningar
```

- `askr-3ds` och `ymer-testbed` bäddar in `game.pak` ur `/home/claude/ymer/target/tmp/askr-e9/flyttad/`.
  Bygg om det först när Askr ändrats: modulen, sedan Askrs e2e `e9_scenario` (och `engine_parity` för
  testbänkens inspelning). Allt i `askr-3ds` utom GPU, HID och SD-kort provas på skrivbordet med
  Askrs `module/e2e/tests/n3ds.rs`.

- CIA: `./package-cia.sh` efter bygget (README.md, "Askr som CIA"). Titel-ID `000400000FA5C200` får
  aldrig ändras; höj `ASKR_CIA_VERSION` för varje utgåva.
- `wasmi` byggs med `opt-level = 3`, resten med `"s"` (`Cargo.toml`): tolken blir 42 % snabbare på PC.

- Bygg bara i `target-3ds`, aldrig i `/home/claude/ymer/target` (den delas
  med andra byggen). Disken är trång: `cargo clean` i `target-3ds` om det
  behövs; ett fullt releasebygge (std + ctru + citro3d) tar ca 350 MB.
- `.cargo/config.toml` sätter `DEVKITPRO=/opt/devkitpro`, men ett värde i
  skalet vinner, så exporten ovan räcker.
- Prova shadern för sig efter varje ändring:
  `picasso -o /tmp/ymer.shbin assets/ymer.v.pica`.
- Det här är en egen workspace. `cargo test --workspace` i Ymers rot rör
  den inte; ändras `crates/ymer-pica`, kör `cargo test -p ymer-pica` där.
- Grenen i `/home/claude/ymer` är `ymer-2`. Byt aldrig gren.

## Fallgropar som redan är fixade

Rör inte de här tillbaka.

| Fel | Fix |
|---|---|
| `romfs_dir = "romfs"` i `Cargo.toml` utan katalogen | Raden borttagen. Annars blir det en `.elf` men ingen `.3dsx`. |
| `.cargo/config.toml` bygger std med `panic_abort`, inte `panic_unwind` | `panic = "abort"` i både `release` och `dev`. |
| picasso: `invalid source2 register` | En uniform (`.fvec`/`.constf`) får bara stå som **första** källoperand (i `mad` som andra). Operanderna i `dp3`, `max`, `mad`, `mul` är omkastade; matematiken är densamma. |
| `citro3d::Error` saknar `Display` och `std::error::Error` | `map_err` till en sträng med `{err:?}`. `shader::Program::new` ger däremot `ctru::Error`, där `?` fungerar. |
| `Program::get_uniform` finns inte | `get_vertex_uniform`. |
| `Library::get` ger `Option` | `.ok_or("…")?`. |
| `Frame<'a>`: livstidsfel i `draw` | `draw<'a>(&'a self, frame: &mut Frame<'a>, …)`, likadant `draw_item`. |
| `anyhow`, `ymer_pica` saknas | Beroenden i `Cargo.toml`. |
| `clear` hittas inte på `ScreenTarget` | `use citro3d::render::Target as _;` i `main.rs`. |
| `#![feature(allocator_api)]` varnar | Borttagen; `Vec::with_capacity_in` behöver ingen flagga på denna nightly. |
| Kameran: `look_at_mat4(..).inverse()` | `look_at_mat4` ger redan vymatrisen. `.inverse()` borttagen här och i `ymer-render-soft`-exemplen `topscreen` och `jamfor`. |
| Djupled: DirectX-z (0..w) ligger helt utanför PICA:s klippvolym (-w..0) | `pica_depth()` i `crates/ymer-pica/src/screen.rs`: z' = z - w, så near -> djup 1, far -> djup 0, som passar citro3d:s `DepthMap(-1, 0)` och `GPU_GREATER` och `clear(.., 0)`. |
| Gränssnittet ritas med en kub, z = ±0.5, och klipps | `Screen::ortho` plattar z till `UI_DEPTH` strax innanför near. |
| Skärmrotationen | `SCREEN_TURNS = 3` (tre kvartsvarv). Det var vad som blev rätt på hårdvara i en tidigare, opushad version. Här oprövat. |
| Klarfärgen på övre skärmen | Framebufferten är BGR8 (24 bit). citro3d skickar färgen orörd till `GX_MemoryFill` med 24-bitarsbredd (kontrollerat i `libcitro3d.a`), som skriver de låga 24 bitarna som B, G, R. Alltså `color_word(..) >> 8` (0x00RRGGBB). |
| PICA:s v = 0 är texturens **sista** rad | `Sprites::upload` lämnar raderna nerifrån och upp. `Citro3dBackend::add_texture` (demon) gör det inte; dess rutmönster är symmetriskt, så det syns inte där. |
| `Frame::draw_arrays` tar slutet **inklusive** sista hörnet | `first..first + count - 1` i `sprite_gpu.rs`. |
| `rename` på `sdmc:/` ersätter inte en fil som finns | `FileStorage` lägger undan den gamla som `.old-<nyckel>`. |
| Ingen sRGB-kodning av vertexfärgen (allt för mörkt, mest gränssnittet) | Shadern kodar färgen med `ex2(lg2(c) / 2.2)` per komponent efter ljuset. Gränssnittet är oupplyst (`params[2].x = 1`). |

## Visa resultat

Det finns ingen emulator i sandlådan. Det enda sättet att se om bilden är
rätt är att Johannes kör `.3dsx`-filen. Be om en bild eller en beskrivning
och jämför mot `cargo run -p ymer-render-soft --example topscreen`.
