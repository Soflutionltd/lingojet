#!/usr/bin/env bash
# Builds the Swift bindings: the Rust library for iOS (device and simulator)
# and macOS, the Swift sources UniFFI writes, and LingojetFFI.xcframework,
# which Package.swift (at the root of the repository) links.
#   bindings/apple/build.sh            all platforms, release
#   bindings/apple/build.sh --macos    macOS only (fast, for `swift test`)
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
out="$root/bindings/apple"
profile=release
if [[ "${1:-}" == "--macos" ]]; then
  targets=(aarch64-apple-darwin)
else
  targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin)
fi

rustup target add "${targets[@]}" >/dev/null
export IPHONEOS_DEPLOYMENT_TARGET=15.0 MACOSX_DEPLOYMENT_TARGET=12.0
for target in "${targets[@]}"; do
  cargo build -p lingojet-ffi --lib --profile "$profile" --target "$target"
done

# The Swift sources and the C header, read from the library itself.
host_lib="$root/target/aarch64-apple-darwin/$profile/liblingojet_ffi.dylib"
generated="$root/target/uniffi-swift"
rm -rf "$generated"
cargo run -q -p lingojet-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$host_lib" --language swift --out-dir "$generated"
mkdir -p "$out/Sources/Lingojet"
cp "$generated/Lingojet.swift" "$out/Sources/Lingojet/Lingojet.swift"
headers="$root/target/uniffi-headers"
rm -rf "$headers" && mkdir -p "$headers"
cp "$generated/LingojetFFI.h" "$headers/"
cat > "$headers/module.modulemap" <<'MAP'
module LingojetFFI {
    header "LingojetFFI.h"
    export *
}
MAP

# One static library per platform (simulators and Macs of both architectures together).
lib() { echo "$root/target/$1/$profile/liblingojet_ffi.a"; }
args=()
merged="$root/target/uniffi-merged"
rm -rf "$merged" && mkdir -p "$merged"
if [[ "${1:-}" == "--macos" ]]; then
  args+=(-library "$(lib aarch64-apple-darwin)" -headers "$headers")
else
  mkdir -p "$merged/ios-sim" "$merged/macos"
  lipo -create "$(lib aarch64-apple-ios-sim)" "$(lib x86_64-apple-ios)" -output "$merged/ios-sim/liblingojet_ffi.a"
  lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$merged/macos/liblingojet_ffi.a"
  args+=(-library "$(lib aarch64-apple-ios)" -headers "$headers")
  args+=(-library "$merged/ios-sim/liblingojet_ffi.a" -headers "$headers")
  args+=(-library "$merged/macos/liblingojet_ffi.a" -headers "$headers")
fi
rm -rf "$out/LingojetFFI.xcframework"
xcodebuild -create-xcframework "${args[@]}" -output "$out/LingojetFFI.xcframework" >/dev/null
echo "built $out/LingojetFFI.xcframework"
