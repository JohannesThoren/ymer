#!/usr/bin/env bash
# Gör askr-3ds.cia (installerbar titel med ikon på HOME-menyn) av askr-3ds.elf.
#
# Bygg först: cargo 3ds build --release (se CLAUDE.md). Sedan: ./package-cia.sh [elf] [cia]
# Verktygen: MAKEROM, BANNERTOOL, CTRTOOL (standard: /home/claude/ctr-tools, byggda ur källkod).
# Bygger, oprövat: ingen installation på en riktig konsol är gjord härifrån.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
tools=${CTR_TOOLS:-/home/claude/ctr-tools}
makerom=${MAKEROM:-$tools/Project_CTR/makerom/bin/makerom}
ctrtool=${CTRTOOL:-$tools/Project_CTR/ctrtool/bin/ctrtool}
bannertool=${BANNERTOOL:-$tools/3ds-bannertool/build/bannertool}
release=${CARGO_TARGET_DIR:-$here/../target-3ds}/armv6k-nintendo-3ds/release
elf=${1:-$release/askr-3ds.elf}
cia=${2:-$release/askr-3ds.cia}
# Höjs för varje utgåva: större.mindre, 0-63 och 0-15. (makerom 0.19 tappar det mellersta talet i
# major.minor.micro: dess VER_MINOR är omdefinierad till 19. Därför används det inte.)
version=${ASKR_CIA_VERSION:-0.1}
title_id=000400000fa5c200

for f in "$makerom" "$bannertool" "$ctrtool" "$elf"; do
  [ -e "$f" ] || { echo "saknas: $f" >&2; exit 1; }
done
IFS=. read -r major micro <<<"$version"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# En halv sekunds tystnad: 16 bitar, mono, 22 050 Hz (22 050 byte ljud).
{
  printf 'RIFF\x46\x56\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00'
  printf '\x22\x56\x00\x00\x44\xac\x00\x00\x02\x00\x10\x00data\x22\x56\x00\x00'
  head -c 22050 /dev/zero
} >"$tmp/tyst.wav"

"$bannertool" makesmdh -s "Askr" -l "Askr" -p "Johannes Thorén" \
  -i "$here/cia/icon.png" -f visible,recordusage -r regionfree -o "$tmp/askr.smdh"
"$bannertool" makebanner -i "$here/cia/banner.png" -a "$tmp/tyst.wav" -o "$tmp/askr.bnr"

# Ingen `-desc`: med en mall struntar makerom i RSF-filens tjänster och systemanrop (ps:ps saknas
# då, och HashMap får inget slumpfrö).
"$makerom" -f cia -target t -exefslogo -rsf "$here/cia/askr.rsf" \
  -elf "$elf" -icon "$tmp/askr.smdh" -banner "$tmp/askr.bnr" \
  -major "$major" -micro "$micro" -o "$tmp/askr.cia"

# Kontroll av det färdiga: titel-ID, version, rättigheter, alla hashar, och att ikon och banner är
# de vi lade in. Signaturerna är alltid (FAIL): de kräver Nintendos nycklar, och en anpassad
# firmware struntar i dem.
"$ctrtool" -v -y --exefsdir="$tmp/exefs" "$tmp/askr.cia" >"$tmp/info.txt" 2>"$tmp/ctrtool.txt"
has() { grep -qE "$1" "$tmp/info.txt" || { echo "kontrollen föll: $2" >&2; exit 1; }; }
has "^Program id: +$title_id \\(GOOD\\)" "titel-ID"
has "TitleVersion: +$major\\.0\\.$micro " "version $version"
has "^ > Direct SDMC" "SD-kortet"
for service in APT:U fs:USER gsp::Gpu hid:USER ps:ps; do has "^ > $service\$" "tjänsten $service"; done
if grep -iE 'hash.*\((FAIL|BAD)' "$tmp/info.txt" >&2; then exit 1; fi
cmp "$tmp/askr.smdh" "$tmp/exefs/icon.bin"
cmp "$tmp/askr.bnr" "$tmp/exefs/banner.bin"

mv "$tmp/askr.cia" "$cia"
echo "$cia"
echo "titel-ID ${title_id^^}, version $version, $(stat -c %s "$cia") byte"
sha256sum "$cia"
[ -z "${VERBOSE:-}" ] || cat "$tmp/info.txt"
