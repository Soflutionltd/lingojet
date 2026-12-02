#!/usr/bin/env bash
# Build the WebAssembly engine into wasm/: the Rust crate for
# wasm32-unknown-unknown with SIMD128, then its JavaScript binding.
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
RUSTFLAGS="-C target-feature=+simd128" LINGOJET_REQUIRE_SIMD=1 \
  cargo build --manifest-path "$root/Cargo.toml" --release \
  --target wasm32-unknown-unknown --features wasm
rm -rf "$here/wasm"
wasm-bindgen --target web --out-dir "$here/wasm" \
  "$root/target/wasm32-unknown-unknown/release/lingojet.wasm"
echo "built $(du -h "$here/wasm/lingojet_bg.wasm" | cut -f1) into $here/wasm"
