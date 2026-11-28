#!/usr/bin/env bash
# Bygger web-sprite för webbläsaren. Resultatet hamnar i games/web-sprite/pkg/.
# Kör sedan t.ex.:  python3 -m http.server -d games/web-sprite 8080
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo build --target wasm32-unknown-unknown --release -p web-sprite

# wasm-bindgen-cli måste ha exakt samma version som wasm-bindgen-craten i Cargo.lock.
want=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
if [ "$have" != "$want" ]; then
  echo "wasm-bindgen-cli saknas eller har fel version (har '$have', behöver '$want')." >&2
  echo "Installera:  cargo install wasm-bindgen-cli --version $want" >&2
  exit 1
fi

wasm-bindgen --target web --out-dir games/web-sprite/pkg \
  target/wasm32-unknown-unknown/release/web-sprite.wasm
echo "Klart: games/web-sprite/pkg"
