# Lingojet

[![CI](https://github.com/Soflutionltd/lingojet/actions/workflows/ci.yml/badge.svg)](https://github.com/Soflutionltd/lingojet/actions/workflows/ci.yml)

**Instant translation that runs on the device.** No server, no API key, no cost per word, and nothing leaves the machine.

Lingojet is a neural machine translation engine written in Rust. It runs the compact, CPU-optimized models published for Firefox Translations (about 35 MB per direction, 58 languages paired with English) and translates a whole email in a few hundredths of a second on a laptop.

## Why Lingojet

- **Fast.** Sentences are translated in parallel across the cores of the machine. On an Apple M2 Pro, a 13-sentence email takes **0.03 s** and a 130-sentence one **0.23 s** (measured, English to French, model already loaded).
- **Light.** The engine adds about **0.6 MB** to an application. A model loads in 15 to 50 ms and is memory-mapped, not copied.
- **Private.** Text is translated on the device. Nothing is sent anywhere.
- **Portable.** Pure Rust, with SIMD kernels for every 64-bit ARM and x86 CPU, picked at startup (see [CPU kernels](#cpu-kernels)), a portable fallback everywhere else, and a WebAssembly build.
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

Long or multi-sentence text goes through `translate_long`, which splits it into sentences (Unicode UAX #29, CJK included) and keeps the original spacing. `translate_texts` does the same for several texts at once, the sentences of all of them in one batch across the cores.

Two languages other than English are translated through English: chain two engines.

## On the command line

`cargo install --git https://github.com/Soflutionltd/lingojet --features cli --bin lingojet` installs the `lingojet` command. Models are downloaded once into the user cache folder, then it works offline.

```sh
lingojet translate --from en --to fr "Thanks for your message."
cat notes.txt | lingojet translate --from en --to de          # line by line, empty lines kept
lingojet translate --from en --to fr --html < page.html       # tags and links kept
lingojet models add en ja                                     # download ahead of time
lingojet models list
```

It suits scripts and plugins that run a program, such as a Lightroom plugin through `LrTasks.execute`. `lingojet site` translates a whole website (below).

## Translate a website

`lingojet site` translates a built site (the `dist` or `build` folder) into other languages, on your machine or in CI: no API, no key, nothing sent anywhere. Each language gets a copy of every page in its own folder (`dist/en/`, `dist/de/`...).

```bash
cargo install --git https://github.com/Soflutionltd/lingojet --features cli --bin lingojet
lingojet site dist --from fr --to en,de,es --site-url https://example.com
```

- **Markup kept**: each sentence is translated whole, and its links, bold, italics and nested elements go back around the words they covered, through the model's alignment (both models of a pivot, French to Russian through English). Code, media, and anything marked `translate="no"` or `class="notranslate"` keep their place untranslated; scripts, styles and `pre` are left alone. Titles, descriptions, social previews, `alt`, `title`, `placeholder` and `aria-label` are translated too.
- **Links**: a link to a page leads to the same page in the same language; images, styles and other files are still reached. With `--site-url`, every page lists its languages for search engines (`hreflang`), the originals included. `--base /docs` for a site served under a path.
- **Translation memory**: `.lingojet/memory.json` keeps the translation of every fragment of the site. A later run translates only what changed (a site of 50 pages republished with one new paragraph translates that paragraph), and the same menu or footer on every page is translated once. Commit the folder to keep it between CI runs.
- **Corrections**: `.lingojet/corrections.json` holds translations written by hand, `{"en": {"<fragment>": "<translation>"}}`, the fragment copied from `memory.json`. They win over the model and are never overwritten.
- **Speed**: a sentence that is a single stretch of text goes through one batch over every core; models are downloaded once, from Lingojet's mirror, into the user cache folder.

Where the translation reorders words, an element follows its words and can come out in two parts; none is dropped. One inside a word the model reads whole (`H<sub>2</sub>O`) is lost. Links side by side, and menus of links, are translated link by link; a line break ends a sentence.

Only what the build writes is translated: pages rendered on demand by a server, or text added by JavaScript after the page loads, need the browser package (roadmap).

### A live site, whatever made it

WordPress, another CMS, a site built with AI: give its address instead of a folder.

```bash
lingojet site https://example.com --from fr --to en,de --out translated
```

Lingojet reads the site's pages (from its home page, its `sitemap.xml` and its links; same site, HTML only, never what `robots.txt` keeps robots out of, at most `--max-pages`) and writes `translated/en/`, `translated/de/`: each a copy ready to be served at its own address, `https://en.example.com` by default (`--target 'https://{lang}.example.com'`, or `'https://example.com/{lang}'`). Links to the pages read lead to the copy; images, styles and files stay on the site. The memory makes later runs short: a page that has not changed is not translated again.

Serve each copy for free on a static host: on Cloudflare Pages, requests to static files are free and unlimited, and a copy is a project with its own domain (`en.example.com`).

### Language switch and the visitor's language

Every translated page gets `lingojet-switch.js`, and the command gives the line to add to the pages of the original site:

- **The visitor's language at once**: a visitor arriving with no choice made, whose browser asks for one of the site's languages, goes straight to the same page in it. Robots never do, so that search engines see every page in its language (Google advises against redirecting on a guessed language).
- **A switch on every page**: the languages, always shown, as their names in their own language (`--switch-style names`, the default), as flags (`flags`), or both (`both`); `--switch-flags en:us,pt:br` picks a flag's country. A click leads to the same page in that language, and the choice is remembered across the site and its copies.
- `--no-switch` leaves both out.

### GitHub Actions

```yaml
- run: npm run build
- uses: Soflutionltd/lingojet@main
  with:
    dir: build
    from: fr
    to: en,de,es
    site-url: https://example.com
```

The action builds the command from its own source once and caches it, and caches the models and the translation memory. For a live site, `dir` is its address; run it on a schedule and deploy the copies:

```yaml
on:
  schedule: [{ cron: "0 3 * * *" }]
jobs:
  translate:
    runs-on: ubuntu-latest
    steps:
      - uses: Soflutionltd/lingojet@main
        with:
          dir: https://example.com
          from: fr
          to: en
          out: translated
      - uses: cloudflare/wrangler-action@v4
        with:
          apiToken: ${{ secrets.CLOUDFLARE_API_TOKEN }}
          command: pages deploy translated/en --project-name=example-en
```

### Vite and SvelteKit

[`vite-plugin-lingojet`](packages/vite-plugin-lingojet) runs `lingojet site` at the end of `vite build`, once the site is written (after the SvelteKit adapter):

```js
import lingojet from 'vite-plugin-lingojet';

export default defineConfig({
	plugins: [
		sveltekit({ adapter: adapter() }),
		lingojet({ from: 'fr', to: ['en', 'de'], dir: 'build', siteUrl: 'https://example.com' })
	]
});
```

With SvelteKit, translate the prerendered pages (`adapter-static`, or `prerender = true`). A translated page loads the next page in full instead of through the client router, which would render the original; once the app starts on it, text Svelte sets from code (the document title, values from `load`) shows in the original language.

## In the browser

[`lingojet`](https://www.npmjs.com/package/lingojet) on npm ([source](packages/lingojet)) runs the engine in the visitor's browser, compiled to WebAssembly with SIMD (relaxed SIMD where the browser has it), in Web Workers, one per spare core up to four: translations the same as the native ones (on a 19-paragraph English page, one sentence of one paragraph comes out worded differently), about 790 words per second on one core of an Apple M2 Max in Chrome, a 1,500-word page in about 0.7 s on four, the part on screen in about 0.25 s. One line translates a live page, offered to the visitor in their language, including what the page adds later:

```html
<script type="module" src="https://cdn.jsdelivr.net/npm/lingojet/src/page.js" data-lingojet data-from="fr"></script>
```

The models come from Lingojet's mirror of Mozilla's, [`lingojet-models`](https://github.com/Soflutionltd/lingojet-models), served at `https://lingojet-models.soflution.com` and cached by the browser: Mozilla's own file server refuses Chrome. `cargo build --target wasm32-unknown-unknown --features wasm` with `-C target-feature=+simd128` (and `+relaxed-simd` for the faster build) builds the engine, `packages/lingojet/build.sh` the package.

## iOS, macOS and Android

Swift and Kotlin bindings, generated with [UniFFI](https://github.com/mozilla/uniffi-rs) from [`bindings/lingojet-ffi`](bindings/lingojet-ffi), run the engine in the app, with its SIMD kernels (i8mm and dotprod on recent iPhones and 64-bit Android phones, NEON on 32-bit ones). A `Translator` downloads its models once into a folder the app picks, then translates with no network; a pair without English goes through English. Every call blocks while it works: call it off the main thread.

```swift
import Lingojet

let models = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    .appendingPathComponent("lingojet").path
let translator = try await Task.detached {
    try Translator.download(from: "en", to: "fr", cacheDir: models, threads: 0)
}.value
let french = translator.translate(text: "Thanks for your message. See you Thursday.")
```

```kotlin
import com.soflution.lingojet.Translator

val translator = withContext(Dispatchers.Default) {
    Translator.download("en", "fr", File(context.filesDir, "lingojet").path, 0u)
}
val french = translator.translate("Thanks for your message. See you Thursday.")
```

`translateTexts` translates several texts together (faster than one by one), `translateHtml` a page or fragment with its tags in place, `Translator.fromFiles` loads models the app ships, `cachedModels` and `removeModel` manage the downloaded ones. [`bindings/apple/build.sh`](bindings/apple/build.sh) builds `LingojetFFI.xcframework` (iOS, the simulator, macOS) for the Swift Package at the root of this repository; [`bindings/android/build.sh`](bindings/android/build.sh) builds the AAR (arm64-v8a, armeabi-v7a, x86_64; minSdk 24). Neither is published yet: build them from this repository.

## Python and Node.js

[`bindings/python`](bindings/python) is the `lingojet` Python package (PyO3, one wheel per platform for Python 3.10 and later), [`bindings/node`](bindings/node) the `lingojet-native` Node package (napi-rs). Neither is published yet: `maturin build --release` and `npm run build` build them.

```python
from lingojet import Translator

translator = Translator.download("en", "fr")
print(translator.translate("Thanks for your message."))
```

```js
import { Translator } from 'lingojet-native'

const translator = await Translator.download('en', 'fr')
console.log(await translator.translate('Thanks for your message.'))
```

Python releases the GIL while it translates, so several threads translate at once; Node translates on libuv's thread pool and returns promises, so the event loop never waits.

## From C and other languages

The `capi` feature builds Lingojet as a C library, the base for C++, Swift, Kotlin, Python, Node, PHP and any language with a C FFI: `cargo build --release --features capi,threads,icu-segmenter` gives a shared library (`liblingojet.so`, `.dylib`, `lingojet.dll`) and a static one (`liblingojet.a`, `lingojet.lib`), with the header [`include/lingojet.h`](include/lingojet.h).

```c
#include "lingojet.h"

LingojetEngine *engine = lingojet_engine_load("model.enfr.intgemm.alphas.bin",
                                              "vocab.enfr.spm", "vocab.enfr.spm");
if (!engine) fprintf(stderr, "%s\n", lingojet_last_error());
lingojet_engine_set_threads(engine, 0);  /* every core */

char *french = lingojet_translate(engine, "Thanks for your message. See you Thursday.");
puts(french);
lingojet_string_free(french);
lingojet_engine_free(engine);
```

Strings are UTF-8. A failing call returns NULL (or -1) and `lingojet_last_error()` says why; a Rust panic never crosses into C. One engine can serve several threads at once. On Windows the SIMD kernels are built with `clang-cl`, part of Visual Studio's LLVM tools.

## Features

| Feature | Adds |
| --- | --- |
| *(default)* `fast` | SIMD kernel where available, memory-mapped models |
| `threads` | Parallel translation of a batch across cores, identical output to a single thread |
| `icu-segmenter` | Unicode sentence splitting for long text |
| `download` | Model discovery, verified local cache, pluggable HTTP client |
| `net` | Built-in HTTPS client for `download` |
| `capi` | The C interface, shared and static libraries |
| `html` | HTML translation that keeps the markup |
| `wasm` | The JavaScript interface, for the browser package |
| `cli` | The `lingojet` command (`lingojet site`), with `html`, `net`, `threads` and `icu-segmenter` |
| `portable` | Scalar kernel only, no C++ toolchain |

## CPU kernels

One build carries a kernel per instruction set (2 to 3 KB of code each) and uses the fastest one the CPU runs, chosen once at startup. `gemm::backend()` names it; `LINGOJET_KERNEL` forces another one by the name in the table below (`dotprod+neon64`, for instance), or `scalar`, to compare them.

| CPU | Kernel | Result |
| --- | --- | --- |
| ARM with i8mm: Apple M2 and later, A15 and later, recent Android | `i8mm+neon64` (usdot) | exact |
| ARM with dotprod: Apple M1, A13, A14, most Android since 2019 | `dotprod+neon64` (sdot) | exact |
| Any 64-bit ARM | `arm64+neon` | exact |
| 32-bit ARM with NEON: every armeabi-v7a Android device | `arm32+neon` | exact |
| x86-64 with AVX-512 VNNI | `avx512vnni+avx512bw` | exact |
| x86-64 with AVX-VNNI | `avxvnni` | exact |
| x86-64 with AVX2 | `avx2` | exact |
| Any x86-64 since 2006 (SSSE3) | `ssse3` | exact |
| WebAssembly with relaxed SIMD: Chrome 114, Firefox 146 and later | `wasm-relaxed-simd` | exact |
| WebAssembly with SIMD128: the other browsers | `wasm-simd128` | exact |

"Exact" means the same integer sums as the scalar kernel, so the same translation on every CPU: `tests/gemm_parity.rs` checks every kernel the CPU runs against it, on adversarial inputs too. The ARM, AVX2 and SSSE3 kernels are Lingojet's own, on gemmology's weight layout: the 64-bit ARM ones compute three rows per loaded weight register (the 32-bit one, with half the registers, one), the x86 ones two, and the x86 ones widen bytes to 16 bits before multiplying, where gemmology's (and Firefox's) sum two products in a 16-bit lane that saturates on extreme values.

Measured on an Apple M2 Pro, which runs all the ARM kernels (English to French, 140 sentences, 1,692 words, `examples/kernel_bench.rs`, December 2026). Every kernel produced the same translation, byte for byte.

| Kernel | 1 core | 8 cores |
| --- | ---: | ---: |
| `i8mm+neon64` | 2,448 words/s | 4,499 words/s |
| `dotprod+neon64` | 2,302 words/s | 4,508 words/s |
| `arm64+neon` | 955 words/s | 3,215 words/s |
| scalar | 812 words/s | 2,535 words/s |

## Models

Lingojet runs Marian int8 models in the format Firefox Translations ships, released by Mozilla under the MPL 2.0 (like this engine). Models are not part of this repository: the command line, the bindings and the browser package download them, once, from Lingojet's mirror of Mozilla's collection, [`lingojet-models`](https://github.com/Soflutionltd/lingojet-models), served from Cloudflare R2 at `https://lingojet-models.soflution.com` (`records.json`, then each file at its relative location) and refreshed every week. Each file is checked against its SHA-256 before use. When the mirror does not answer, native downloads fall back to Mozilla's servers, which hold the same files. `LINGOJET_RECORDS_URL` points them at another copy: its files are read next to its records file.

What a direction weighs, from Mozilla's registry (December 2026):

| Architecture | Model | Vocabulary | Pairs released |
|---|---|---|---|
| `base-memory` | 31.6 MB | 0.8 MB | 67 |
| `tiny` | about 17 MB | 0.8 MB | 45 |

- Mozilla releases one architecture per pair: `tiny` where it has no `base-memory` model (Danish, Swedish, Turkish, Hindi and others). Only en-az, en-ta, hu-en and ru-en offer both, so `tiny` is not a smaller option for French, German, Spanish or Italian.
- The lexical shortlist (`lex.*`, 4.4 to 4.8 MB) is an opt-in speed/quality trade, measured on en-fr (35 email-like sentences, Apple M2 Pro, one thread, December 2026):
  - as a filter (`with_shortlist`, then `translate_batch`): 1.37x faster, but 4 sentences out of 35 change, two of them for the worse ("je vous écrirai" for "je vous écris");
  - as a draft (`greedy_batch_speculative`): output identical to full-vocabulary decoding, but 0.81x to 0.89x the speed, so slower.
  Without it, the output is the model's own and nothing is lost.
- Lossless compression has little left to take. On the en-fr model (31.6 MB): gzip -9 22.4 MB (what Mozilla serves), zstd 22.5 MB, xz 22.6 MB, and the order-0 entropy of its bytes is 22.9 MB. Downloads are already compressed; a model kept zstd-compressed on disk saves about 9 MB per direction, at the cost of about 30 ms to decompress on load and of the memory map (it is then held in memory).
- An application may download only the directions its users need. A mail client reads with `xx-en` and `en-yy` and writes with the reverse, so it can fetch the writing direction the first time it is used.
- Quality: on Mozilla's COMET benchmark (`evaluation/comet-results.md` in mozilla/firefox-translations-models), the English to French, Spanish, German, Italian and Portuguese models score 1.2 to 2.5 % below Google Translate.

## Tests

```bash
python3 scripts/fetch_test_models.py
LINGOJET_REQUIRE_MODELS=1 cargo test --release --features threads,icu-segmenter,cli
python3 scripts/c_smoke.py
```

The first command downloads the English to French, English to Russian and French to English models the end-to-end tests translate with (into `models/`, ignored by git). With `LINGOJET_REQUIRE_MODELS`, a missing model fails the tests instead of skipping them; with `LINGOJET_REQUIRE_SIMD`, a SIMD kernel that does not build fails the build. CI runs all of it on Linux, macOS and Windows, each on x86-64 and ARM, once per kernel the CPU runs, and translates a site with the GitHub action and the Vite plugin.

## Roadmap: help wanted

Lingojet aims to be the translation engine you can drop anywhere. Contributions are welcome on:

- **Browsers and the web**: faster WebAssembly kernels (relaxed SIMD's int8 dot product), several cores.
- **WordPress**: a plugin that translates pages on the visitor's device.
- **Mobile**: dotprod and i8mm for 32-bit Android on 64-bit chips, an Android demo app.
- **Windows and Linux** desktop packaging.
- **GPU and neural engines**: Metal, Apple Neural Engine, Vulkan.
- **x86 kernels** computing several rows per weight load, as the ARM ones do, measured on real AVX2 and VNNI CPUs.
- **Site translation**: more site generators (Astro, Next.js static export, Hugo), Paraglide message files.
- **Smaller, faster models**: distillation and quantization recipes.
- **Benchmarks** on more hardware and language pairs.

Open an issue to discuss a direction before a large change. Every pull request runs the CI above.

## License

Mozilla Public License 2.0. See `LICENSE` and `NOTICE`.
