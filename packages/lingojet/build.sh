#!/usr/bin/env bash
# Build the WebAssembly engine into wasm/, twice: the Rust crate for
# wasm32-unknown-unknown with relaxed SIMD (wasm/lingojet-relaxed*: Chrome 114,
# Firefox 146 and later) and with SIMD128 only (wasm/lingojet*: the others),
# each with its JavaScript binding. The worker loads the one the browser runs.
# Needs: rustup target add wasm32-unknown-unknown, and the wasm-bindgen
# command of the same version as the crate's wasm-bindgen
# (cargo install wasm-bindgen-cli --version <it> --locked).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
wanted=$(cargo metadata --manifest-path "$root/Cargo.toml" --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "wasm-bindgen"))')
have=$(wasm-bindgen --version | cut -d' ' -f2)
if [ "$wanted" != "$have" ]; then
  echo "wasm-bindgen $have is installed, the crate uses $wanted:" >&2
  echo "  cargo install wasm-bindgen-cli --version $wanted --locked" >&2
  exit 1
fi
rm -rf "$here/wasm" "$here/wasm-relaxed"
build() { # <target features> <output folder>
  RUSTFLAGS="-C target-feature=$1" LINGOJET_REQUIRE_SIMD=1 \
    cargo build --manifest-path "$root/Cargo.toml" --release \
    --target wasm32-unknown-unknown --features wasm
  wasm-bindgen --target web --out-dir "$2" \
    "$root/target/wasm32-unknown-unknown/release/lingojet.wasm"
}
build +simd128 "$here/wasm"
build +simd128,+relaxed-simd "$here/wasm-relaxed"
# One binding serves both: the builds export and import the same names.
if ! cmp -s "$here/wasm/lingojet.js" "$here/wasm-relaxed/lingojet.js"; then
  echo "the relaxed SIMD and SIMD128 builds need different JavaScript bindings" >&2
  exit 1
fi
mv "$here/wasm-relaxed/lingojet_bg.wasm" "$here/wasm/lingojet-relaxed_bg.wasm"
rm -rf "$here/wasm-relaxed"
for file in lingojet_bg.wasm lingojet-relaxed_bg.wasm; do
  echo "built $(du -h "$here/wasm/$file" | cut -f1) into $here/wasm/$file"
done
