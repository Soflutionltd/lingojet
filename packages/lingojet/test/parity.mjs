// Both WebAssembly builds (relaxed SIMD and SIMD128) translate exactly as the
// native one, and read the model list of the mirror.
//   node test/parity.mjs <model folder> <texts file> <native translations file>
// Needs the package built (./build.sh) and the network for the mirror check.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const [folder, textsFile, nativeFile] = process.argv.slice(2);
assert.ok(nativeFile, 'usage: node test/parity.mjs <model folder> <texts file> <native translations file>');

const file = (test) => join(folder, readdirSync(folder).find(test));
const model = readFileSync(file((name) => name.includes('.intgemm') && name.endsWith('.bin')));
const vocab = readFileSync(file((name) => name.endsWith('.spm')));
const texts = readFileSync(textsFile, 'utf8').split('\n').filter((line) => line.length);
const native = readFileSync(nativeFile, 'utf8').split('\n').filter((line) => line.length);

// Each build in a fresh instance of the binding: initSync replaces the module.
for (const [wasm, expected] of [
	['lingojet-relaxed_bg.wasm', 'wasm-relaxed-simd'],
	['lingojet_bg.wasm', 'wasm-simd128']
]) {
	const binding = await import(`../wasm/lingojet.js?${wasm}`);
	binding.initSync({ module: readFileSync(new URL(`../wasm/${wasm}`, import.meta.url)) });
	assert.equal(binding.kernel(), expected, `${wasm} runs its SIMD kernel`);
	const translator = new binding.Translator(model, vocab, vocab);
	assert.deepEqual(translator.translateTexts(texts), native, `${wasm}: WebAssembly and native translations are identical`);
	const [html] = translator.translateHtml(['Please read <a href="/terms">our terms</a> before you <b>sign up</b>.']);
	assert.match(html, /<a href="\/terms">[^<]+<\/a>/);
	assert.match(html, /<b>[^<]+<\/b>/);
	translator.free();
	console.log(`lingojet ${expected}: ${texts.length} texts identical to native, HTML kept`);
}
const { modelPlan } = await import('../wasm/lingojet.js?lingojet_bg.wasm');

const records = await (await fetch('https://lingojet-models.soflution.com/records.json')).text();
const plan = JSON.parse(modelPlan(records, 'fr', 'ru'));
assert.equal(plan.pivot, 'en');
assert.deepEqual(plan.legs.map((leg) => `${leg.src}-${leg.trg}`), ['fr-en', 'en-ru']);
assert.match(plan.legs[0].model.url, /\/fr\/fr-en\/[^/]+\/model\.fren\./);
console.log('lingojet wasm: mirror read');
