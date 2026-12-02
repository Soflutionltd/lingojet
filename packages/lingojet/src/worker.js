// The Web Worker that downloads the models, keeps them in the browser's
// cache, and translates: the page never waits on it.
//
// Messages in:  { id, type: 'load', from, to, recordsUrl?, filesUrl?, share? }
//               { id, type: 'loadBytes', legs, pivot }
//               { id, type: 'translateTexts', texts }
//               { id, type: 'translateHtml', fragments }
//               { id, type: 'rules' }
// Messages out: { id, ok: true, result } | { id, ok: false, error }
//               { type: 'progress', file, index, count, loaded, total }
//
// 'load' downloads the models; with `share`, its result also carries their
// bytes (`legs`), for 'loadBytes' to load the same models in another worker
// without downloading them again.

import init, {
	Translator,
	decompress,
	htmlRules,
	kernel,
	modelPlan
} from '../wasm/lingojet.js';

// The model list, and model files as downloaded (compressed) by earlier
// versions: read once more, then replaced by the copy below.
const CACHE = 'lingojet-models-v1';
// The model files decompressed and checked: read back in milliseconds, where
// decompressing and checking a 30 MB model again takes a few hundred.
const RAW_CACHE = 'lingojet-models-raw-v1';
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
async function openCache(name = CACHE) {
	return typeof caches === 'undefined' ? null : caches.open(name);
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
 * A model file, downloaded once (its address names one version only),
 * checked against its checksum, and kept decompressed. `fresh` skips the
 * kept copy (found damaged).
 * @returns {Promise<{ bytes: Uint8Array, kept: boolean }>}
 */
async function file(spec, progress, fresh = false) {
	const raw = await openCache(RAW_CACHE);
	const kept = fresh ? undefined : await raw?.match(spec.url);
	if (kept) return { bytes: await bytesOf(kept, progress), kept: true };
	if (fresh) await raw?.delete(spec.url);
	const cache = await openCache();
	let bytes = null;
	const cached = await cache?.match(spec.url);
	if (cached) {
		try {
			bytes = decompress(await bytesOf(cached, progress), spec.sha256 ?? undefined);
		} catch {
			// Damaged: downloaded again below.
		}
		await cache?.delete(spec.url);
	}
	if (!bytes) {
		const response = await fetch(spec.url);
		if (!response.ok) throw new Error(`${spec.url}: HTTP ${response.status}`);
		bytes = decompress(await bytesOf(response, progress), spec.sha256 ?? undefined);
	}
	// `decompress` returns a copy out of WebAssembly memory, on an ArrayBuffer of its own.
	await keep(raw, spec.url, new Response(/** @type {Uint8Array<ArrayBuffer>} */ (bytes)));
	return { bytes, kept: false };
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
	/** @param {boolean} fresh */
	const download = async (fresh) => {
		/** @type {{ model: Uint8Array, srcVocab: Uint8Array, trgVocab: Uint8Array }[]} */
		const legs = [];
		let kept = false;
		let index = 0;
		/** @param {any} spec */
		const get = async (spec) => {
			const got = await file(spec, progress(index++), fresh);
			kept ||= got.kept;
			return got.bytes;
		};
		for (const leg of plan.legs) {
			const model = await get(leg.model);
			const srcVocab = await get(leg.srcVocab);
			const trgVocab = leg.trgVocab.url === leg.srcVocab.url ? srcVocab : await get(leg.trgVocab);
			legs.push({ model, srcVocab, trgVocab });
		}
		return { legs, kept };
	};
	let { legs, kept } = await download(false);
	try {
		build(legs, plan.pivot);
	} catch (error) {
		// A kept copy that no longer loads was damaged in the cache: once more from the network.
		if (!kept) throw error;
		({ legs, kept } = await download(true));
		build(legs, plan.pivot);
	}
	return { kernel: kernel(), pivot: plan.pivot, legs: message.share ? legs : undefined };
}

/** Load the models from their bytes. @param {{ model: Uint8Array, srcVocab: Uint8Array, trgVocab: Uint8Array }[]} legs @param {string | null} pivot */
function build(legs, pivot) {
	const translators = legs.map(({ model, srcVocab, trgVocab }) => new Translator(model, srcVocab, trgVocab));
	translator?.free();
	translator = translators.length === 1 ? translators[0] : Translator.pivot(translators[0], translators[1], /** @type {string} */ (pivot));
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
			case 'loadBytes':
				await ready;
				build(data.legs, data.pivot);
				result = { kernel: kernel(), pivot: data.pivot };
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
