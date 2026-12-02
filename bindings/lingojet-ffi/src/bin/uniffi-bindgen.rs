//! Writes the Swift and Kotlin sources of the bindings:
//! `cargo run -p lingojet-ffi --features bindgen --bin uniffi-bindgen -- generate --library <lib> --language swift --out-dir <dir>`.

fn main() {
    uniffi::uniffi_bindgen_main()
}
