# lingojet

Translate text and web pages in the browser, on the visitor's device: private (nothing leaves the device), free, no API key, offline once a language is loaded. The [Lingojet](https://github.com/Soflutionltd/lingojet) engine compiled to WebAssembly with SIMD, running in Web Workers (one per spare CPU core, up to four) so the page never waits.

The models are Mozilla's (Firefox Translations, 58 languages to and from English, others through English), served from Lingojet's mirror, `https://lingojet-models.soflution.com`, and kept in the browser's cache after the first download (22 to 45 MB per direction).

## A page, with one line

```html
<script type="module" src="https://cdn.jsdelivr.net/npm/lingojet/src/page.js" data-lingojet data-from="fr"></script>
```

The visitor is offered the translation into their language ("Translate this page into English?", in their language); their answer is remembered. The page is translated in place, the visible part first, then the rest, then whatever the page adds later (comments, content loaded on the fly), and the original comes back with one click.

| Attribute | |
| --- | --- |
| `data-from` | The page's language (default: `<html lang>`) |
| `data-to` | The language to translate into (default: the visitor's) |
| `data-auto` | Translate without asking |
| `data-records`, `data-files` | The model list and files, if you serve your own copy |

Links, bold, code and anything marked `translate="no"` keep their place. Text alone is changed in its own text node, so Svelte, React and other frameworks keep updating it; a sentence holding a link is replaced by the translated nodes.

## From code

```bash
npm install lingojet
```

```js
import { createTranslator, supported } from 'lingojet';
import { translatePage } from 'lingojet/page';

if (supported()) {
	const translator = await createTranslator({ from: 'fr', to: 'en', onProgress: console.log });
	await translator.translate('Bonjour le monde.'); // "Hello world."
	await translator.translateHtml(['Lisez <a href="/cgv">nos conditions</a>.']);
	const page = await translatePage({ from: 'fr', to: 'en', translator });
	page.restore(); // the original back
}
```

## Requirements

WebAssembly SIMD: Chrome 91, Firefox 89, Safari 16.4 or later (`supported()` says). Where the browser has relaxed SIMD (Chrome 114, Firefox 146 and later), a faster build runs: on one core of an Apple M2 Max, about 790 words per second in Chrome, and about 335 on the SIMD128 build. Four workers translate a 1,500-word page in about 0.6 s there.

Each worker holds its own copy of the models: about 85 MB of memory (160 MB through a pivot, where two workers at most run by default). `createTranslator({ workers })` sets how many.

## Build and test

```bash
./build.sh   # Rust with the wasm32-unknown-unknown target, and wasm-bindgen-cli of the crate's version
node test/parity.mjs ../../models/enfr test/texts.txt <native translations>
```

`demo/index.html` is a page to try it on, `demo/check.html` one with a link that has a click listener and a field with a typed value, both of which must survive the translation (serve this folder over HTTP).

## License

MPL-2.0. The models are Mozilla's, under the MPL 2.0.
