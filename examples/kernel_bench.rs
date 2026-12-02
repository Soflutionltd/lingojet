//! End-to-end translation speed on each GEMM kernel this machine runs.
//!
//! Translates a corpus of blank-line-separated blocks (one sentence per line,
//! one `translate_batch` per block) with the engine on one thread, then on all
//! cores (feature `threads`), and prints the wall time and words per second.
//! The kernel is chosen with `LINGOJET_KERNEL` (a name from
//! `gemm::available_kernels()`, or `scalar`); run it once per kernel:
//!
//! ```text
//! for k in "i8mm+neon64" "dotprod+neon64" "arm64+neon" scalar; do
//!   LINGOJET_KERNEL=$k cargo run --release --example kernel_bench \
//!     --features fast,threads -- <model dir> <corpus>
//! done
//! ```
//!
//! The model directory holds the `.intgemm*.bin` model and its `.spm`
//! vocabulary. The translations are printed to stderr's last line as a hash, so
//! runs on different kernels can be checked to produce the same text.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;

use lingojet::engine::Engine;

fn find(dir: &Path, suffix: &str) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(suffix))
        .unwrap_or_else(|| panic!("no *{suffix} in {}", dir.display()))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(dir), Some(corpus)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: kernel_bench <model dir> <corpus>");
        std::process::exit(2);
    };
    let dir = Path::new(dir);
    let model = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            let name = path.to_string_lossy();
            name.contains(".intgemm") && name.ends_with(".bin")
        })
        .unwrap_or_else(|| panic!("no model in {}", dir.display()));
    let vocab = find(dir, ".spm");
    let text = std::fs::read_to_string(corpus).unwrap_or_else(|error| panic!("{corpus}: {error}"));
    let blocks: Vec<Vec<&str>> = text
        .split("\n\n")
        .map(|block| {
            block
                .lines()
                .filter(|line| !line.trim().is_empty())
                .collect()
        })
        .filter(|block: &Vec<&str>| !block.is_empty())
        .collect();
    let words: usize = blocks
        .iter()
        .flatten()
        .map(|line| line.split_whitespace().count())
        .sum();

    let loaded = Instant::now();
    let load = || Engine::load(&model, &vocab, &vocab).expect("the model loads");
    drop(load());
    println!(
        "kernel {} | first load {:.0} ms | {} blocks, {words} words",
        lingojet::gemm::backend(),
        loaded.elapsed().as_secs_f64() * 1e3,
        blocks.len()
    );

    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut previous: Option<u64> = None;
    for threads in [1, cores.min(8)] {
        let engine = load().with_threads(threads);
        // One warm-up pass, then the best of five.
        let run = || -> Vec<Vec<String>> {
            blocks
                .iter()
                .map(|block| engine.translate_batch(block))
                .collect()
        };
        let mut out = run();
        let mut best = f64::MAX;
        for _ in 0..5 {
            let started = Instant::now();
            out = run();
            best = best.min(started.elapsed().as_secs_f64());
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        out.hash(&mut hasher);
        let hash = hasher.finish();
        if let Some(previous) = previous {
            assert_eq!(
                previous, hash,
                "the translation changed with the thread count"
            );
        }
        previous = Some(hash);
        println!(
            "  {threads} thread(s): {:.1} ms, {:.0} words/s",
            best * 1e3,
            words as f64 / best
        );
    }
    eprintln!("translation hash {:016x}", previous.unwrap_or_default());
}
