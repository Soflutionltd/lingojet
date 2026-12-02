// The WebAssembly build translates exactly as the native one, and reads the
// model list of the mirror.
//   node test/parity.mjs <model folder> <texts file> <native translations file>
// Needs the package built (./build.sh) and the network for the mirror check.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { initSync, kernel, modelPlan, Translator } from '../wasm/lingojet.js';

const [folder, textsFile, nativeFile] = process.argv.slice(2);
assert.ok(nativeFile, 'usage: node test/parity.mjs <model folder> <texts file> <native translations file>');
initSync({ module: readFileSync(new URL('../wasm/lingojet_bg.wasm', import.meta.url)) });
assert.equal(kernel(), 'wasm-simd128', 'the SIMD kernel runs');

const file = (test) => join(folder, readdirSync(folder).find(test));
const vocab = readFileSync(file((name) => name.endsWith('.spm')));
const translator = new Translator(readFileSync(file((name) => name.includes('.intgemm') && name.endsWith('.bin'))), vocab, vocab);

const texts = readFileSync(textsFile, 'utf8').split('\n').filter((line) => line.length);
const native = readFileSync(nativeFile, 'utf8').split('\n').filter((line) => line.length);
assert.deepEqual(translator.translateTexts(texts), native, 'WebAssembly and native translations are identical');

const [html] = translator.translateHtml(['Please read <a href="/terms">our terms</a> before you <b>sign up</b>.']);
assert.match(html, /<a href="\/terms">[^<]+<\/a>/);
assert.match(html, /<b>[^<]+<\/b>/);

const records = await (await fetch('https://lingojet-models.soflution.com/records.json')).text();
const plan = JSON.parse(modelPlan(records, 'fr', 'ru'));
assert.equal(plan.pivot, 'en');
assert.deepEqual(plan.legs.map((leg) => `${leg.src}-${leg.trg}`), ['fr-en', 'en-ru']);
assert.match(plan.legs[0].model.url, /\/fr\/fr-en\/[^/]+\/model\.fren\./);
console.log(`lingojet wasm: ${texts.length} texts identical to native, HTML kept, mirror read`);
