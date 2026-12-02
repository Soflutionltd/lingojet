// The Web Worker that downloads the models, keeps them in the browser's
// cache, and translates: the page never waits on it.
//
// Messages in:  { id, type: 'load', from, to, recordsUrl?, filesUrl? }
//               { id, type: 'translateTexts', texts }
//               { id, type: 'translateHtml', fragments }
//               { id, type: 'rules' }
// Messages out: { id, ok: true, result } | { id, ok: false, error }
//               { type: 'progress', file, index, count, loaded, total }

import init, {
	Translator,
	decompress,
	htmlRules,
	kernel,
	modelPlan
} from '../wasm/lingojet.js';

const CACHE = 'lingojet-models-v1';
// The models are Mozilla's, served from Lingojet's own mirror
// (github.com/Soflutionltd/lingojet-models): Mozilla's file server refuses
// Chrome (HTTP 406). A site may serve its own copy: recordsUrl and filesUrl.
const MIRROR = 'https://lingojet-models.soflution.com';
// The file root the model list names; replaced by the mirror's.
const MOZILLA_FILES = 'https://firefox-settings-attachments.cdn.mozilla.net';
// The relaxed SIMD build where the browser runs it (Chrome 114, Firefox 146 and
// later): a module using `i32x4.relaxed_dot_i8x16_i7x16_add_s`, the
// instruction its kernel uses, validates only there.
const RELAXED_PROBE = new Uint8Array([
	0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 19, 1, 17, 0, 65, 0, 253, 15,
	65, 0, 253, 15, 65, 0, 253, 15, 253, 147, 2, 11
]);
const WASM = WebAssembly.validate(RELAXED_PROBE) ? '../wasm/lingojet-relaxed_bg.wasm' : '../wasm/lingojet_bg.wasm';
const ready = init({ module_or_path: new URL(WASM, import.meta.url) });
/** @type {Translator | null} */
let translator = null;

/** The cache, where the browser has one (secure pages). */
async function openCache() {
	return typeof caches === 'undefined' ? null : caches.open(CACHE);
}

/** Keep a copy in the cache; a cache that is full or refused (private mode) only means no copy. */
async function keep(cache, url, response) {
	try {
		await cache?.put(url, response);
	} catch {
		// The download still serves this time.
	}
}

/** The model list: from the network, or the cached copy offline. */
async function records(url) {
	const cache = await openCache();
	let response;
	try {
		response = await fetch(url);
		if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
	} catch (error) {
		const cached = await cache?.match(url);
		if (cached) return cached.text();
		throw error;
	}
	await keep(cache, url, response.clone());
	return response.text();
}

/** The bytes of a response, telling `progress` how many arrived. @param {Response} response */
async function bytesOf(response, progress) {
	const total = Number(response.headers.get('content-length')) || 0;
	const reader = response.body?.getReader();
	if (!reader) return new Uint8Array(await response.arrayBuffer());
	const parts = [];
	let loaded = 0;
	for (;;) {
		const { done, value } = await reader.read();
		if (done) break;
		parts.push(value);
		loaded += value.length;
		progress(loaded, Math.max(total, loaded));
	}
	const bytes = new Uint8Array(loaded);
	let at = 0;
	for (const part of parts) {
		bytes.set(part, at);
		at += part.length;
	}
	return bytes;
}

/**
 * A model file, downloaded once (its address names one version only) and
 * checked: a damaged copy in the cache is dropped and downloaded again.
 */
async function file(spec, progress) {
	const cache = await openCache();
	const cached = await cache?.match(spec.url);
	if (cached) {
		try {
			return decompress(await bytesOf(cached, progress), spec.sha256 ?? undefined);
		} catch {
			await cache?.delete(spec.url);
		}
	}
	const response = await fetch(spec.url);
	if (!response.ok) throw new Error(`${spec.url}: HTTP ${response.status}`);
	const compressed = await bytesOf(response.clone(), progress);
	const bytes = decompress(compressed, spec.sha256 ?? undefined);
	await keep(cache, spec.url, response);
	return bytes;
}

async function load(message) {
	await ready;
	const plan = JSON.parse(modelPlan(await records(message.recordsUrl ?? `${MIRROR}/records.json`), message.from, message.to));
	const mirror = String(message.filesUrl ?? MIRROR).replace(/\/+$/, '');
	const specs = [];
	for (const leg of plan.legs) {
		for (const spec of [leg.model, leg.srcVocab, leg.trgVocab]) spec.url = spec.url.replace(MOZILLA_FILES, mirror);
		specs.push(leg.model, leg.srcVocab);
		if (leg.trgVocab.url !== leg.srcVocab.url) specs.push(leg.trgVocab);
	}
	// Progress over every file: the one it is at, out of how many, and that file's bytes.
	const progress = (index) => (loaded, total) =>
		postMessage({ type: 'progress', file: specs[index].name, index: index + 1, count: specs.length, loaded, total });
	const legs = [];
	let index = 0;
	for (const leg of plan.legs) {
		const model = await file(leg.model, progress(index++));
		const srcVocab = await file(leg.srcVocab, progress(index++));
		const trgVocab = leg.trgVocab.url === leg.srcVocab.url ? srcVocab : await file(leg.trgVocab, progress(index++));
		legs.push(new Translator(model, srcVocab, trgVocab));
	}
	translator?.free();
	translator = legs.length === 1 ? legs[0] : Translator.pivot(legs[0], legs[1], plan.pivot);
	return { kernel: kernel(), pivot: plan.pivot };
}

function loaded() {
	if (!translator) throw new Error('no language loaded');
	return translator;
}

addEventListener('message', async ({ data }) => {
	try {
		let result;
		switch (data.type) {
			case 'load':
				result = await load(data);
				break;
			case 'translateTexts':
				result = loaded().translateTexts(data.texts);
				break;
			case 'translateHtml':
				result = loaded().translateHtml(data.fragments);
				break;
			case 'rules':
				await ready;
				result = JSON.parse(htmlRules());
				break;
			default:
				throw new Error(`unknown message ${data.type}`);
		}
		postMessage({ id: data.id, ok: true, result });
	} catch (error) {
		postMessage({ id: data.id, ok: false, error: String(error?.message ?? error) });
	}
});
