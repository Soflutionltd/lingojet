// Builds a small Vite site with the plugin and checks the French copy.
//   node test.mjs <path to the lingojet command>
// Needs `vite` installed where Node finds it, and the network (or the en-fr
// model in the cache) for the first run.

import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { build } from 'vite';
import lingojet from './index.js';

const bin = process.argv[2];
assert.ok(bin, 'usage: node test.mjs <lingojet command>');

const root = mkdtempSync(join(tmpdir(), 'vite-plugin-lingojet-'));
writeFileSync(
	join(root, 'index.html'),
	'<!doctype html><html lang="en"><head><title>Welcome</title></head>' +
		'<body><p>Read <a href="/about.html">more about us</a> today.</p>' +
		'<script type="module" src="/main.js"></script></body></html>'
);
writeFileSync(join(root, 'main.js'), 'document.body.dataset.ready = "yes";\n');

await build({
	root,
	logLevel: 'warn',
	plugins: [lingojet({ from: 'en', to: ['fr'], bin })]
});

const french = readFileSync(join(root, 'dist/fr/index.html'), 'utf8');
assert.match(french, /<html lang="fr">/);
// about.html is not a page of this site: the link is left as it is.
assert.match(french, /<a href="\/about.html">/);
assert.doesNotMatch(french, /Read /);
assert.match(french, /src="\/assets\/index-[\w-]+\.js"/, 'the script is still reached');
const memory = JSON.parse(readFileSync(join(root, '.lingojet/memory.json'), 'utf8'));
assert.equal(memory.from, 'en');
assert.ok(Object.keys(memory.translations.fr).length > 0);

assert.throws(() => lingojet({ from: 'en', to: [] }), /`to` must list language codes/);
assert.throws(() => lingojet({ from: '../x', to: ['fr'] }), /`from` must be a language code/);
console.log('vite-plugin-lingojet: ok');
