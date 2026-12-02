#!/usr/bin/env bash
# Builds the Kotlin bindings: the Rust library for each Android ABI (cargo-ndk),
# the Kotlin sources UniFFI writes, and the AAR.
#   bindings/android/build.sh          native libraries, sources, AAR
#   bindings/android/build.sh --host   only the library for this machine and
#                                      the sources (for the unit tests)
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
android="$root/bindings/android"

# The library for this machine: uniffi-bindgen reads the interface from it,
# and the unit tests load it.
cargo build -p lingojet-ffi --lib --release
case "$(uname -s)" in
  Darwin) host_lib="$root/target/release/liblingojet_ffi.dylib" ;;
  *) host_lib="$root/target/release/liblingojet_ffi.so" ;;
esac
generated="$root/target/uniffi-kotlin"
rm -rf "$generated"
cargo run -q -p lingojet-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$host_lib" --language kotlin --no-format --out-dir "$generated"
sources="$android/lingojet/src/main/kotlin/com/soflution/lingojet"
mkdir -p "$sources"
cp "$generated/com/soflution/lingojet/lingojet_ffi.kt" "$sources/Lingojet.kt"
[[ "${1:-}" == "--host" ]] && exit 0

: "${ANDROID_NDK_HOME:=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}/ndk/30.0.16248370}"
export ANDROID_NDK_HOME
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android >/dev/null
cargo ndk --platform 24 -t arm64-v8a -t x86_64 build -p lingojet-ffi --lib --release
# 32-bit ARM has no SIMD kernel yet (the scalar one runs): exempt from
# LINGOJET_REQUIRE_SIMD, which still holds for arm64-v8a and x86_64.
LINGOJET_REQUIRE_SIMD= cargo ndk --platform 24 -t armeabi-v7a build -p lingojet-ffi --lib --release
# Only the bindings' library: cargo-ndk's -o would also copy the engine's own C library.
jni="$android/lingojet/src/main/jniLibs"
rm -rf "$jni"
for pair in arm64-v8a:aarch64-linux-android armeabi-v7a:armv7-linux-androideabi x86_64:x86_64-linux-android; do
  mkdir -p "$jni/${pair%%:*}"
  cp "$root/target/${pair#*:}/release/liblingojet_ffi.so" "$jni/${pair%%:*}/"
done
(cd "$android" && ./gradlew --quiet :lingojet:assembleRelease)
echo "built $android/lingojet/build/outputs/aar/lingojet-release.aar"
