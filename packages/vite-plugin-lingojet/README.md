# vite-plugin-lingojet

Translate a Vite or SvelteKit site into other languages at build time, on your machine or in CI, with [Lingojet](https://github.com/Soflutionltd/lingojet): no API, no key, nothing sent anywhere.

At the end of `vite build`, once the site is written (after the SvelteKit adapter), the plugin runs `lingojet site`, which writes a translated copy of every page per language (`build/en/`, `build/de/`...), keeps the markup, points links to the same language, and keeps a translation memory in `.lingojet/` so that a later build translates only what changed.

## Install

The plugin runs the `lingojet` command:

```bash
cargo install --git https://github.com/Soflutionltd/lingojet --features cli --bin lingojet
```

## Use

```js
// vite.config.js
import { sveltekit } from '@sveltejs/kit/vite';
import adapter from '@sveltejs/adapter-static';
import lingojet from 'vite-plugin-lingojet';

export default {
	plugins: [
		sveltekit({ adapter: adapter() }),
		lingojet({ from: 'fr', to: ['en', 'de'], dir: 'build', siteUrl: 'https://example.com' })
	]
};
```

| Option | |
| --- | --- |
| `from` | The language the site is written in |
| `to` | The languages to translate it into |
| `dir` | The built site; defaults to Vite's `build.outDir`; with SvelteKit, the adapter's folder (`build`) |
| `siteUrl` | The address of the site, for `hreflang` links |
| `base` | The path the site is served under, if not the root |
| `memory` | The memory and corrections folder (`.lingojet`) |
| `threads` | CPU cores to use (all by default) |
| `bin` | The `lingojet` command, if not on the `PATH` |

With SvelteKit, translate the prerendered pages. A translated page loads the next page in full instead of through the client router; once the app starts on it, text Svelte sets from code (the document title, values from `load`) shows in the original language.

## Test

```bash
npm install --no-save vite
node test.mjs /path/to/lingojet
```

## License

MPL-2.0
