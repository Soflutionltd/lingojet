// Lingojet in the browser: translation on the visitor's device, in Web
// Workers (one per spare CPU core, up to four), with models downloaded once
// from Mozilla and kept in the browser's cache.

const LANGUAGE = /^[A-Za-z0-9_-]{1,16}$/;
/** Workers at most by default: past four, a page is not faster and memory grows. */
const MAX_WORKERS = 4;
/** Words of one job: a call's texts are cut into jobs this size, shared out among the workers. */
const JOB_WORDS = 120;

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
 * One worker: its messages, answered in order, and whether it is busy.
 * @param {Worker} worker
 * @param {(progress: { file: string, index: number, count: number, loaded: number, total: number }) => void} [onProgress]
 */
function connect(worker, onProgress) {
	let next = 0;
	/** @type {Map<number, { done: (value: any) => void, fail: (error: Error) => void }>} */
	const waiting = new Map();
	/** Set once the worker is stopped or broken: calls then fail at once. @type {Error | null} */
	let gone = null;
	/** @param {Error} error */
	const stop = (error) => {
		gone = error;
		for (const call of waiting.values()) call.fail(error);
		waiting.clear();
	};
	worker.addEventListener('message', ({ data }) => {
		if (data.type === 'progress') {
			onProgress?.({ file: data.file, index: data.index, count: data.count, loaded: data.loaded, total: data.total });
			return;
		}
		const call = waiting.get(data.id);
		if (!call) return;
		waiting.delete(data.id);
		if (data.ok) call.done(data.result);
		else call.fail(new Error(`lingojet: ${data.error}`));
	});
	worker.addEventListener('error', (event) => stop(new Error(`lingojet: ${event.message}`)));
	return {
		/** @param {Record<string, unknown>} message @returns {Promise<any>} */
		ask: (message) =>
			new Promise((done, fail) => {
				if (gone) return fail(gone);
				const id = next++;
				waiting.set(id, { done, fail });
				worker.postMessage({ ...message, id });
			}),
		/** @param {Error} error */
		stop: (error) => {
			worker.terminate();
			stop(error);
		},
		/** Stopped, or broken (an error thrown in it, out of memory). */
		gone: () => gone !== null
	};
}

/** @param {string} text */
const wordCount = (text) => text.split(/\s+/).length;

/**
 * Cut `items` into runs of about `JOB_WORDS` words, an item never cut.
 * @param {string[]} items @returns {{ start: number, items: string[] }[]}
 */
function jobs(items) {
	/** @type {{ start: number, items: string[] }[]} */
	const out = [];
	let start = 0;
	let words = 0;
	items.forEach((item, index) => {
		words += wordCount(item);
		if (words >= JOB_WORDS || index === items.length - 1) {
			out.push({ start, items: items.slice(start, index + 1) });
			start = index + 1;
			words = 0;
		}
	});
	return out;
}

/**
 * Load the translation from `from` to `to` (through English when no model
 * links them directly) and return what translates with it. The first worker
 * downloads the models and translates as soon as they are in; the others
 * load the same bytes meanwhile and join in.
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
	const cores = typeof navigator === 'undefined' ? 1 : navigator.hardwareConcurrency || 1;
	const wanted = options.worker ? 1 : (options.workers ?? Math.min(MAX_WORKERS, Math.max(1, cores - 1)));
	if (!Number.isInteger(wanted) || wanted < 1) {
		throw new Error('lingojet: `workers` must be a whole number, 1 or more');
	}
	const url = new URL('./worker.js', import.meta.url);
	const first = connect(options.worker ?? startWorker(url), options.onProgress);

	/** @type {{ kernel: string, pivot: string | null, legs?: unknown }} */
	let info;
	try {
		info = await first.ask({
			type: 'load',
			from,
			to,
			recordsUrl: options.recordsUrl,
			filesUrl: options.filesUrl,
			share: wanted > 1
		});
	} catch (error) {
		// A worker started here is not left running for nothing.
		if (!options.worker) first.stop(/** @type {Error} */ (error));
		throw error;
	}

	/** Workers ready to translate, workers still loading, and the jobs waiting for one. */
	const pool = [first];
	/** @type {Set<ReturnType<typeof connect>>} */
	const starting = new Set();
	const idle = [first];
	/** @type {{ message: Record<string, unknown>, done: (value: any) => void, fail: (error: Error) => void }[]} */
	const queue = [];
	/** Set once disposed or a worker broke: calls then fail at once. @type {Error | null} */
	let gone = null;
	/** @param {Error} error */
	const fail = (error) => {
		if (gone) return;
		gone = error;
		for (const worker of [...pool, ...starting]) worker.stop(error);
		for (const job of queue.splice(0)) job.fail(error);
	};
	const pump = () => {
		while (idle.length && queue.length) {
			const worker = /** @type {ReturnType<typeof connect>} */ (idle.shift());
			const job = /** @type {(typeof queue)[number]} */ (queue.shift());
			worker.ask(job.message).then(
				(result) => {
					job.done(result);
					idle.push(worker);
					pump();
				},
				(error) => {
					if (!worker.gone()) {
						// This job failed, the worker still works.
						job.fail(error);
						idle.push(worker);
						pump();
						return;
					}
					// The worker broke (now or while idle): the job goes to another, if any is left.
					pool.splice(pool.indexOf(worker), 1);
					if (pool.length === 0 && starting.size === 0) {
						job.fail(error);
						fail(error);
						return;
					}
					queue.unshift(job);
					pump();
				}
			);
		}
	};
	/** @param {Record<string, unknown>} message @returns {Promise<any>} */
	const run = (message) =>
		new Promise((done, failJob) => {
			if (gone) return failJob(gone);
			queue.push({ message, done, fail: failJob });
			pump();
		});
	/**
	 * Translate `items` as jobs shared out among the workers, in order: a later
	 * call's jobs wait behind an earlier one's.
	 * @param {'translateTexts' | 'translateHtml'} type @param {string[]} items
	 */
	const translateAll = async (type, items) => {
		const field = type === 'translateTexts' ? 'texts' : 'fragments';
		const parts = await Promise.all(jobs(items).map((job) => run({ type, [field]: job.items })));
		return parts.flat();
	};

	// The other workers load the bytes the first downloaded, then join in;
	// through a pivot (two models each) at most two by default, for memory.
	const count = info.pivot && options.workers === undefined ? Math.min(wanted, 2) : wanted;
	if (info.legs) {
		for (let index = 1; index < count; index++) {
			const worker = connect(startWorker(url));
			starting.add(worker);
			worker.ask({ type: 'loadBytes', legs: info.legs, pivot: info.pivot }).then(
				() => {
					starting.delete(worker);
					if (gone) return;
					pool.push(worker);
					idle.push(worker);
					pump();
				},
				// A browser short of memory runs fewer workers: slower, not wrong.
				(error) => {
					starting.delete(worker);
					worker.stop(error);
					if (gone) return;
					if (pool.length === 0 && starting.size === 0) fail(error);
					else console.warn(`lingojet: one translation worker less (${error.message})`);
				}
			);
		}
		// Copied into each worker's message: this page keeps no copy of the models.
		delete info.legs;
	}

	return {
		from,
		to,
		pivot: info.pivot,
		kernel: info.kernel,
		translate: async (text) => (await translateAll('translateTexts', [String(text)]))[0],
		translateTexts: (texts) => translateAll('translateTexts', texts.map(String)),
		translateHtml: (fragments) => translateAll('translateHtml', fragments.map(String)),
		rules: () => run({ type: 'rules' }),
		dispose: () => fail(new Error('lingojet: the translator was disposed'))
	};
}
