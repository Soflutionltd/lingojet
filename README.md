# Lingojet

**Instant translation that runs on the device.** No server, no API key, no cost per word, and nothing leaves the machine.

Lingojet is a neural machine translation engine written in Rust. It runs the compact, CPU-optimized models published for Firefox Translations (about 35 MB per direction, 58 languages paired with English) and translates a whole email in a few hundredths of a second on a laptop.

## Why Lingojet

- **Fast.** Sentences are translated in parallel across the cores of the machine. On an Apple M2 Pro, a 13-sentence email takes **0.03 s** and a 130-sentence one **0.23 s** (measured, English to French, model already loaded).
- **Light.** The engine adds about **0.6 MB** to an application. A model loads in 15 to 50 ms and is memory-mapped, not copied.
- **Private.** Text is translated on the device. Nothing is sent anywhere.
- **Portable.** Pure Rust, with a SIMD kernel for Apple silicon (i8mm) and x86-64 (AVX2), a portable fallback everywhere else, and a WebAssembly build.
- **Free.** MPL 2.0: usable in closed and open products alike.

| Same email, same model, same Mac | Time |
| --- | ---: |
| Lingojet, 8 cores | **0.032 s** |
| Bergamot (C++ engine of Firefox), native | 0.145 s |
| Apple Translation framework | 5.8 s |

## Quick start

```toml
[dependencies]
lingojet = { git = "https://github.com/Soflutionltd/lingojet", features = ["threads", "icu-segmenter"] }
```

```rust
use lingojet::engine::Engine;

let engine = Engine::load_mmapped(
    "models/en-fr/model.enfr.intgemm.alphas.bin",
    "models/en-fr/vocab.enfr.spm",
    "models/en-fr/vocab.enfr.spm",
)?
.with_threads(8);

let french = engine.translate_batch(&[
    "Thanks for your message.",
    "Let me know if Thursday works for you.",
]);
```

Long or multi-sentence text goes through `translate_long`, which splits it into sentences (Unicode UAX #29, CJK included) and keeps the original spacing.

Two languages other than English are translated through English: chain two engines.

## Features

| Feature | Adds |
| --- | --- |
| *(default)* `fast` | SIMD kernel where available, memory-mapped models |
| `threads` | Parallel translation of a batch across cores, identical output to a single thread |
| `icu-segmenter` | Unicode sentence splitting for long text |
| `download` | Model discovery, verified local cache, pluggable HTTP client |
| `net` | Built-in HTTPS client for `download` |
| `portable` | Scalar kernel only, no C++ toolchain |

## Models

Lingojet runs Marian int8 models in the format Firefox Translations ships. Models are not part of this repository. Host the files you depend on yourself rather than relying on Firefox's own servers, which are provisioned for Firefox.

What a direction weighs, from Mozilla's registry (December 2026):

| Architecture | Model | Vocabulary | Pairs released |
|---|---|---|---|
| `base-memory` | 31.6 MB | 0.8 MB | 67 |
| `tiny` | about 17 MB | 0.8 MB | 45 |

- Mozilla releases one architecture per pair: `tiny` where it has no `base-memory` model (Danish, Swedish, Turkish, Hindi and others). Only en-az, en-ta, hu-en and ru-en offer both, so `tiny` is not a smaller option for French, German, Spanish or Italian.
- The lexical shortlist (`lex.*`, 4.4 to 4.8 MB) speeds decoding up. Used to restrict the output vocabulary, it can change a word against full-vocabulary decoding; used as a draft (`greedy_speculative`), the output stays identical to full-vocabulary decoding and the shortlist only adds speed.
- An application may download only the directions its users need. A mail client reads with `xx-en` and `en-yy` and writes with the reverse, so it can fetch the writing direction the first time it is used.
- Quality: on Mozilla's COMET benchmark (`evaluation/comet-results.md` in mozilla/firefox-translations-models), the English to French, Spanish, German, Italian and Portuguese models score 1.2 to 2.5 % below Google Translate.

## Roadmap: help wanted

Lingojet aims to be the translation engine you can drop anywhere. Contributions are welcome on:

- **Browsers and the web**: an npm package on top of the WebAssembly build, a drop-in script for any website.
- **WordPress**: a plugin that translates pages on the visitor's device.
- **Mobile**: Swift and Kotlin bindings for iOS and Android.
- **Windows and Linux** desktop builds and packaging.
- **GPU and neural engines**: Metal, Apple Neural Engine, Vulkan.
- **HTML-aware translation** that keeps markup intact.
- **Smaller, faster models**: distillation and quantization recipes.
- **Benchmarks** on more hardware and language pairs.

Open an issue to discuss a direction before a large change. Every pull request runs `cargo test --all-features`.

## License

Mozilla Public License 2.0. See `LICENSE` and `NOTICE`.
