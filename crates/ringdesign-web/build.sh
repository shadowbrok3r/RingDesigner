#!/usr/bin/env bash
# Builds the designer page into dist/.
set -euo pipefail
cd "$(dirname "$0")"
root=$(cd ../.. && pwd)
tools="$HOME/.cache/trunk"
RINGDESIGN_ASSETS_ONLY=GEMS cargo build --manifest-path "$root/Cargo.toml" --profile web --target wasm32-unknown-unknown -p ringdesign-web
rm -rf dist.new
cp -r web dist.new
"$tools/wasm-bindgen-0.2.126/wasm-bindgen" --target web --no-typescript --out-dir dist.new/engine "$root/target/wasm32-unknown-unknown/web/ringdesign_web.wasm"
if [ "${1:-}" != quick ]; then
  "$tools/wasm-opt-version_129/bin/wasm-opt" -O3 --all-features -o dist.new/engine/small.wasm dist.new/engine/ringdesign_web_bg.wasm
  mv dist.new/engine/small.wasm dist.new/engine/ringdesign_web_bg.wasm
fi
rm -rf dist
mv dist.new dist
[ "${1:-}" = quick ] || find dist -type f ! -name '*.woff2' -exec brotli -q 11 -k {} +
du -b dist/engine/ringdesign_web_bg.wasm
[ "${1:-}" = quick ] || wc -c dist/engine/ringdesign_web_bg.wasm.br
