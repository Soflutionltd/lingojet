// Lingojet in the browser: translation on the visitor's device, in a Web
// Worker, with models downloaded once from Mozilla and kept in the
// browser's cache.

const LANGUAGE = /^[A-Za-z0-9_-]{1,16}$/;

/**
 * Whether this browser runs Lingojet: WebAssembly with SIMD128 (Chrome 91,
 * Firefox 89, Safari 16.4 and later) and Web Workers.
 * @returns {boolean}
 */
export function supported() {
	if (typeof WebAssembly !== 'object' || typeof Worker === 'undefined') return false;
	// A module whose function returns a v128: valid only with SIMD128.
	const simd = new Uint8Array([
		0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0,
		253, 15, 253, 98, 11
	]);
	return WebAssembly.validate(simd);
}

/**
 * The worker, also when this file is served from another site (a CDN): a
 * page may only start a worker from its own site, so then it starts a
 * one-line one that imports this one.
 * @param {URL} url
 * @returns {Worker}
 */
function startWorker(url) {
	if (typeof location === 'undefined' || url.origin === location.origin) {
		return new Worker(url, { type: 'module' });
	}
	const source = `import ${JSON.stringify(url.href)};`;
	const blob = new Blob([source], { type: 'text/javascript' });
	return new Worker(URL.createObjectURL(blob), { type: 'module' });
}

/**
 * Load the translation from `from` to `to` (through English when no model
 * links them directly) and return what translates with it.
 * @param {import('./index.d.ts').TranslatorOptions} options
 * @returns {Promise<import('./index.d.ts').Translator>}
 */
export async function createTranslator(options) {
	const { from, to } = options ?? {};
	if (!LANGUAGE.test(from ?? '') || !LANGUAGE.test(to ?? '')) {
		throw new Error('lingojet: `from` and `to` must be language codes, such as "fr" and "en"');
	}
	if (!supported()) {
		throw new Error('lingojet: this browser lacks WebAssembly SIMD (Chrome 91, Firefox 89, Safari 16.4 or later)');
	}
	const worker = options.worker ?? startWorker(new URL('./worker.js', import.meta.url));
	let next = 0;
	/** @type {Map<number, { done: (value: any) => void, fail: (error: Error) => void }>} */
	const waiting = new Map();
	worker.addEventListener('message', ({ data }) => {
		if (data.type === 'progress') {
			options.onProgress?.({ file: data.file, index: data.index, count: data.count, loaded: data.loaded, total: data.total });
			return;
		}
		const call = waiting.get(data.id);
		if (!call) return;
		waiting.delete(data.id);
		if (data.ok) call.done(data.result);
		else call.fail(new Error(`lingojet: ${data.error}`));
	});
	/** Set once the worker is stopped or broken: calls then fail at once. @type {Error | null} */
	let gone = null;
	const stop = (error) => {
		gone = error;
		for (const call of waiting.values()) call.fail(error);
		waiting.clear();
	};
	worker.addEventListener('error', (event) => stop(new Error(`lingojet: ${event.message}`)));
	/** @param {Record<string, unknown>} message */
	const ask = (message) =>
		new Promise((done, fail) => {
			if (gone) return fail(gone);
			const id = next++;
			waiting.set(id, { done, fail });
			worker.postMessage({ ...message, id });
		});

	/** @type {{ kernel: string, pivot: string | null }} */
	let info;
	try {
		info = await ask({ type: 'load', from, to, recordsUrl: options.recordsUrl, filesUrl: options.filesUrl });
	} catch (error) {
		// A worker started here is not left running for nothing.
		if (!options.worker) worker.terminate();
		throw error;
	}
	return {
		from,
		to,
		pivot: info.pivot,
		kernel: info.kernel,
		translate: async (text) => (await ask({ type: 'translateTexts', texts: [String(text)] }))[0],
		translateTexts: (texts) => ask({ type: 'translateTexts', texts: texts.map(String) }),
		translateHtml: (fragments) => ask({ type: 'translateHtml', fragments: fragments.map(String) }),
		rules: () => ask({ type: 'rules' }),
		dispose: () => {
			worker.terminate();
			stop(new Error('lingojet: the translator was disposed'));
		}
	};
}
