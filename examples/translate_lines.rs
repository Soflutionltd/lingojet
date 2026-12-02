//! Translate standard input, one text per line, with the model in a folder:
//! the native reference the WebAssembly build is checked against
//! (`packages/lingojet/test/parity.mjs`).
//!
//!     cargo run --release --example translate_lines -- models/enfr < texts.txt

use std::io::{BufRead, Write};

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| panic!("usage: translate_lines <model folder> < texts"));
    let dir = std::path::Path::new(&dir);
    let find = |wanted: &dyn Fn(&str) -> bool| {
        std::fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(wanted)
            })
            .unwrap_or_else(|| panic!("no model or vocabulary in {}", dir.display()))
    };
    let model = find(&|name| name.contains(".intgemm") && name.ends_with(".bin"));
    let vocab = find(&|name| name.ends_with(".spm"));
    let engine = lingojet::engine::Engine::load(&model, &vocab, &vocab).expect("the model loads");
    let lines: Vec<String> = std::io::stdin()
        .lock()
        .lines()
        .map(|line| line.expect("standard input"))
        .collect();
    let texts: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut out = std::io::stdout().lock();
    for translation in engine.translate_texts(&texts) {
        writeln!(out, "{translation}").expect("standard output");
    }
}
