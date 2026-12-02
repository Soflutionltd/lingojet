// Translate a live page in the visitor's browser, in place: the visible part
// first, then the rest, then whatever the page adds later. The original can
// be put back at any time.
//
// As a script tag, it offers the translation to the visitor first:
//   <script type="module" src=".../lingojet/src/page.js" data-lingojet data-from="fr"></script>
// data-from: the page's language (default: <html lang>); data-to: the
// language to translate into (default: the visitor's); data-auto: translate
// without asking; data-records and data-files: the model list and the files,
// if not Lingojet's mirror (a copy of your own).
//
// From code: import { translatePage } from 'lingojet/page';

import { createTranslator, supported } from './index.js';

const STORE = 'lingojet';
/** Words per request, about: small, so that each lands on the page as soon as it is translated. */
const BATCH_WORDS = 50;
/** Translations kept for repeats; the oldest go beyond this many. */
const MEMO_MAX = 5000;

/** The words of the offer, in the visitor's language. */
const WORDS = {
	en: ['Translate this page into {lang}?', 'Translate', 'No thanks', 'Downloading the translator… {pct}', 'Translating…', 'Translated into {lang} on your device.', 'Show original', 'Translation failed.'],
	fr: ['Traduire cette page en {lang} ?', 'Traduire', 'Non merci', 'Téléchargement du traducteur… {pct}', 'Traduction…', 'Traduit en {lang} sur votre appareil.', "Voir l'original", 'La traduction a échoué.'],
	de: ['Diese Seite auf {lang} übersetzen?', 'Übersetzen', 'Nein danke', 'Übersetzer wird geladen… {pct}', 'Wird übersetzt…', 'Auf Ihrem Gerät ins {lang} übersetzt.', 'Original anzeigen', 'Übersetzung fehlgeschlagen.'],
	es: ['¿Traducir esta página al {lang}?', 'Traducir', 'No, gracias', 'Descargando el traductor… {pct}', 'Traduciendo…', 'Traducido al {lang} en tu dispositivo.', 'Ver original', 'La traducción ha fallado.'],
	it: ['Tradurre questa pagina in {lang}?', 'Traduci', 'No, grazie', 'Download del traduttore… {pct}', 'Traduzione in corso…', 'Tradotto in {lang} sul tuo dispositivo.', "Mostra l'originale", 'Traduzione non riuscita.'],
	pt: ['Traduzir esta página para {lang}?', 'Traduzir', 'Não, obrigado', 'A transferir o tradutor… {pct}', 'A traduzir…', 'Traduzido para {lang} no seu dispositivo.', 'Ver original', 'A tradução falhou.'],
	nl: ['Deze pagina naar het {lang} vertalen?', 'Vertalen', 'Nee, bedankt', 'Vertaler downloaden… {pct}', 'Bezig met vertalen…', 'Op je apparaat naar het {lang} vertaald.', 'Origineel tonen', 'Vertalen mislukt.'],
	pl: ['Przetłumaczyć tę stronę na {lang}?', 'Przetłumacz', 'Nie, dziękuję', 'Pobieranie tłumacza… {pct}', 'Tłumaczenie…', 'Przetłumaczono na {lang} na Twoim urządzeniu.', 'Pokaż oryginał', 'Tłumaczenie nie powiodło się.'],
	ru: ['Перевести эту страницу на {lang}?', 'Перевести', 'Нет, спасибо', 'Загрузка переводчика… {pct}', 'Перевод…', 'Переведено на {lang} на вашем устройстве.', 'Показать оригинал', 'Не удалось перевести.'],
	ja: ['このページを{lang}に翻訳しますか？', '翻訳する', 'いいえ', '翻訳ツールをダウンロード中… {pct}', '翻訳中…', 'お使いのデバイスで{lang}に翻訳しました。', '原文を表示', '翻訳に失敗しました。'],
	zh: ['将此页面翻译为{lang}？', '翻译', '不用了', '正在下载翻译器… {pct}', '正在翻译…', '已在您的设备上翻译为{lang}。', '显示原文', '翻译失败。'],
	ko: ['이 페이지를 {lang}(으)로 번역할까요?', '번역', '아니요', '번역기 다운로드 중… {pct}', '번역 중…', '기기에서 {lang}(으)로 번역했습니다.', '원문 보기', '번역에 실패했습니다.']
};

const primary = (lang) => String(lang).toLowerCase().split(/[-_]/)[0];

/** @param {string} text */
const collapse = (text) => text.replace(/[ \t\n\r\f]+/g, ' ');

/** @param {string} text */
const escapeText = (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/**
 * Translate `options.root` (the whole page by default) in place.
 * @param {import('./index.d.ts').PageOptions} options
 * @returns {Promise<import('./index.d.ts').PageTranslation>}
 */
export async function translatePage(options) {
	const root = options.root ?? document.body;
	const translator =
		options.translator ??
		(await createTranslator({
			from: options.from,
			to: options.to,
			onProgress: options.onProgress,
			filesUrl: options.filesUrl,
			recordsUrl: options.recordsUrl
		}));
	/** @type {Record<string, string[]>} */
	let rules;
	try {
		rules = await translator.rules();
	} catch (error) {
		if (!options.translator) translator.dispose();
		throw error;
	}
	const sets = Object.fromEntries(Object.entries(rules).map(([key, names]) => [key, new Set(names)]));
	/** Nodes this translation put in the page. */
	const ours = new WeakSet();
	/** Text nodes translated in place, with their translation. @type {WeakMap<Node, string>} */
	const inPlace = new WeakMap();
	/** @type {({ inserted: Node[], original: Node[], moved: { node: Node, parent: Node, next: Node | null }[] } | { texts: { node: Node, original: string }[] })[]} */
	const applied = [];
	/** @type {MutationObserver | null} */
	let observer = null;
	/** @type {{ element: Element, name: string, value: string }[]} */
	const attributes = [];
	/** @type {Map<string, string>} */
	const memo = new Map();
	const originalTitle = document.title;
	const html = document.documentElement;
	const originalLang = html.getAttribute('lang');
	const originalDir = html.getAttribute('dir');

	/** @param {Element} element */
	const untranslatable = (element) =>
		element.getAttribute('translate')?.toLowerCase() === 'no' ||
		element.classList.contains('notranslate') ||
		element.hasAttribute('data-lingojet-ui') ||
		element.isContentEditable;

	/** @param {Element} element @param {number} depth @returns {string} */
	const kind = (element, depth = 32) => {
		const name = element.localName;
		if (sets.skipped.has(name)) return 'skip';
		if (name === 'br') return 'break';
		if (sets.atomic.has(name)) return 'atomic';
		const inline = sets.inline.has(name);
		if (untranslatable(element)) return inline ? 'atomic' : 'skip';
		if (inline && depth > 0 && [...element.children].every((child) => ['inline', 'atomic', 'break'].includes(kind(child, depth - 1)))) {
			return 'inline';
		}
		return 'block';
	};

	/** @param {Node} node @returns {boolean} */
	const hasText = (node) =>
		node.nodeType === Node.TEXT_NODE
			? /[^ \t\n\r\f]/.test(node.nodeValue ?? '')
			: node.nodeType === Node.ELEMENT_NODE && kind(/** @type {Element} */ (node)) === 'inline' && [...node.childNodes].some(hasText);

	/** Already translated: put in by this translation, or translated in place and unchanged since. @param {Node} node */
	const translated = (node) => ours.has(node) || (inPlace.has(node) && inPlace.get(node) === node.nodeValue);

	/** The runs of text and inline elements under `container`; translated nodes end a run. @param {Element} container @param {Node[][]} out */
	const runs = (container, out) => {
		/** @type {Node[]} */
		let run = [];
		/** Only white space: nothing to translate, left out of a run's edges. @param {Node} node */
		const blank = (node) => node.nodeType === Node.TEXT_NODE && !/[^ \t\n\r\f]/.test(node.nodeValue ?? '');
		const flush = () => {
			while (run.length && blank(run[0])) run.shift();
			while (run.length && blank(run[run.length - 1])) run.pop();
			if (run.some(hasText)) out.push(run);
			run = [];
		};
		for (const child of container.childNodes) {
			if (translated(child)) flush();
			else if (child.nodeType === Node.TEXT_NODE || child.nodeType === Node.COMMENT_NODE) run.push(child);
			else if (child.nodeType === Node.ELEMENT_NODE) {
				const type = kind(/** @type {Element} */ (child));
				if (type === 'inline' || type === 'atomic') run.push(child);
				else {
					flush();
					if (type === 'block') runs(/** @type {Element} */ (child), out);
				}
			}
		}
		flush();
		return out;
	};

	/** @param {Node} node @returns {string} */
	const serialize = (node) => {
		if (node.nodeType === Node.TEXT_NODE) return escapeText(node.nodeValue ?? '');
		if (node.nodeType === Node.COMMENT_NODE) return `<!--${node.nodeValue}-->`;
		return /** @type {Element} */ (node).outerHTML;
	};

	/** On screen now, or near it. @param {Node[]} run */
	const visible = (run) => {
		const element = run.find((node) => node.nodeType === Node.ELEMENT_NODE) ?? run[0].parentElement;
		if (!(element instanceof Element)) return false;
		const box = element.getBoundingClientRect();
		return box.bottom >= -200 && box.top <= innerHeight + 200;
	};

	/** An element kept whole inside a run (code, a field, a word not to translate). @param {Node} node */
	const isAtomic = (node) => node.nodeType === Node.ELEMENT_NODE && kind(/** @type {Element} */ (node)) === 'atomic';

	/**
	 * The shape of a list of nodes: its elements and where text and comments
	 * sit, adjacent texts as one; an element kept whole counts without its content.
	 * @param {Node[]} nodes @returns {string}
	 */
	const shape = (nodes) => {
		let out = '';
		for (const node of nodes) {
			if (node.nodeType === Node.TEXT_NODE) {
				if (!out.endsWith('T')) out += 'T';
			} else if (node.nodeType === Node.COMMENT_NODE) out += 'C';
			else if (node.nodeType === Node.ELEMENT_NODE) {
				const element = /** @type {Element} */ (node);
				out += isAtomic(element) ? `<${element.localName}/>` : `<${element.localName}>${shape([...element.childNodes])}</>`;
			}
		}
		return out;
	};

	/**
	 * Pair the texts of the page with those of a translation of the same shape:
	 * each group of adjacent page texts with the translated text in its place.
	 * @param {Node[]} page @param {Node[]} translated @param {{ nodes: Node[], text: string }[]} out
	 */
	const pairTexts = (page, translated, out) => {
		let at = 0;
		for (const node of translated) {
			if (node.nodeType === Node.TEXT_NODE) {
				const group = [];
				while (at < page.length && page[at].nodeType === Node.TEXT_NODE) group.push(page[at++]);
				out.push({ nodes: group, text: node.nodeValue ?? '' });
				continue;
			}
			while (at < page.length && page[at].nodeType === Node.TEXT_NODE) at++;
			const own = page[at++];
			if (node.nodeType === Node.ELEMENT_NODE && !isAtomic(own)) pairTexts([...own.childNodes], [...node.childNodes], out);
		}
		return out;
	};

	/**
	 * Put a translation in place of a run. When the translation has the run's
	 * shape (the same elements, only their words changed), the page's own text
	 * nodes take the new words: elements stay, with what was typed in a field
	 * and the listeners frameworks put on them. Otherwise the run is replaced by
	 * the translated nodes, the run's own fields and code moved in unchanged.
	 * @param {Node[]} run @param {string} html
	 */
	const apply = (run, html) => {
		const first = run[0];
		const parent = first.parentNode;
		if (!parent || !run.every((node) => node.parentNode === parent)) return;
		const template = document.createElement('template');
		template.innerHTML = html;
		const fresh = [...template.content.childNodes];
		if (fresh.length === 0) return;
		if (shape(run) === shape(fresh)) {
			const entry = { texts: /** @type {{ node: Node, original: string }[]} */ ([]) };
			for (const { nodes, text } of pairTexts(run, fresh, [])) {
				nodes.forEach((node, index) => {
					entry.texts.push({ node, original: node.nodeValue ?? '' });
					node.nodeValue = index === 0 ? text : '';
					inPlace.set(node, node.nodeValue);
				});
			}
			applied.push(entry);
			return;
		}
		// Where the run ends, read before its fields move into the translation.
		const next = run[run.length - 1].nextSibling;
		// The run's fields and code, nested ones included, in order; a nested one goes back where it was on restore.
		const kept = run.flatMap((node) =>
			isAtomic(node) ? [node] : node instanceof Element ? [...node.querySelectorAll('*')].filter(isAtomic) : []
		);
		const moved = [];
		for (const stand of [...template.content.querySelectorAll('*')].filter(isAtomic)) {
			const index = kept.findIndex((own) => own.nodeName === stand.nodeName);
			if (index < 0) continue;
			const own = kept.splice(index, 1)[0];
			if (!run.includes(own) && own.parentNode) moved.push({ node: own, parent: own.parentNode, next: own.nextSibling });
			stand.replaceWith(own);
		}
		const inserted = [...template.content.childNodes];
		for (const node of inserted) {
			ours.add(node);
			if (node instanceof Element) node.querySelectorAll('*').forEach((inner) => ours.add(inner));
		}
		parent.insertBefore(template.content, next);
		for (const node of run) if (node.parentNode === parent && !inserted.includes(node) && !ours.has(node)) parent.removeChild(node);
		applied.push({ inserted, original: run, moved });
	};

	/** The run still as it was read: nothing moved, translated or changed since. @param {Node[]} run @param {(string | null)[]} read */
	const unchanged = (run, read) =>
		run.every((node, index) => node.isConnected && node.parentNode === run[0].parentNode && !translated(node) && (read[index] === null || node.nodeValue === read[index]));

	/**
	 * Translate the runs under `container`, the visible ones first: every batch
	 * is asked for at once, in that order (the workers take them in turn), and
	 * each is put on the page as soon as it is back.
	 * @param {Element} container
	 */
	const translateRuns = async (container) => {
		const found = runs(container, []);
		found.sort((a, b) => Number(visible(b)) - Number(visible(a)));
		/** Fragments asked for and not back yet: one request per fragment. @type {Map<string, Promise<string>>} */
		const asked = new Map();
		/** @param {string[]} fragments */
		const ask = (fragments) => {
			const translated = translator.translateHtml(fragments);
			fragments.forEach((fragment, index) => asked.set(fragment, translated.then((list) => list[index])));
		};
		/** @type {{ run: Node[], read: (string | null)[], fragment: string }[][]} */
		const batches = [];
		/** @type {{ run: Node[], read: (string | null)[], fragment: string }[]} */
		let batch = [];
		let words = 0;
		const close = () => {
			const missing = [...new Set(batch.map(({ fragment }) => fragment).filter((fragment) => !memo.has(fragment) && !asked.has(fragment)))];
			if (missing.length) ask(missing);
			batches.push(batch);
			batch = [];
			words = 0;
		};
		for (const run of found) {
			const fragment = run.map(serialize).join('');
			batch.push({ run, read: run.map((node) => (node.nodeType === Node.TEXT_NODE ? node.nodeValue : null)), fragment });
			words += run.reduce((count, node) => count + (node.textContent ?? '').split(/\s+/).length, 0);
			// The first request is the first run alone: on screen as early as can be.
			if (words >= BATCH_WORDS || batches.length === 0) close();
		}
		if (batch.length) close();
		await Promise.all(
			batches.map(async (group) => {
				const translations = await Promise.all(group.map(({ fragment }) => memo.get(fragment) ?? asked.get(fragment)));
				if (stopped) return;
				group.forEach(({ fragment }, index) => memo.set(fragment, /** @type {string} */ (translations[index])));
				for (const key of memo.keys()) {
					if (memo.size <= MEMO_MAX) break;
					memo.delete(key);
				}
				// The translations at hand: the memo may have let go of an old one just now.
				group.forEach(({ run, read }, index) => {
					if (unchanged(run, read)) apply(run, /** @type {string} */ (translations[index]));
				});
				// Its own changes are not news to the observer.
				observer?.takeRecords();
			})
		);
	};

	/** Translate the attributes read as text, and the page title. @param {Element} container */
	const translateAttributes = async (container) => {
		const found = [];
		const walk = (element) => {
			if (kind(element) === 'skip' || untranslatable(element)) return;
			for (const name of sets.textAttributes) {
				const value = element.getAttribute(name);
				if (value?.trim()) found.push({ element, name, value });
			}
			const button = element.localName === 'input' && ['submit', 'button', 'reset'].includes(element.getAttribute('type')?.toLowerCase() ?? '');
			if (button && element.getAttribute('value')?.trim()) found.push({ element, name: 'value', value: element.getAttribute('value') });
			for (const child of element.children) walk(child);
		};
		walk(container);
		const fresh = found.filter(({ element, name }) => !attributes.some((done) => done.element === element && done.name === name));
		if (fresh.length === 0) return;
		const translated = await translator.translateTexts(fresh.map(({ value }) => collapse(value).trim()));
		if (stopped) return;
		fresh.forEach((entry, index) => {
			attributes.push(entry);
			entry.element.setAttribute(entry.name, translated[index]);
		});
		observer?.takeRecords();
	};

	/** One pass at a time: two would translate the same runs twice, and the second would take the first's words as the originals. */
	let queue = Promise.resolve();
	/** @param {() => Promise<void>} task */
	const serial = (task) => {
		const run = queue.then(task);
		queue = run.catch(() => {});
		return run;
	};
	let stopped = false;
	/** @type {Set<Element>} */
	const pending = new Set();
	let timer = 0;

	const restore = () => {
		stopped = true;
		observer?.disconnect();
		clearTimeout(timer);
		for (const entry of applied.reverse()) {
			if ('texts' in entry) {
				for (const { node, original } of entry.texts) {
					// A text the page changed since keeps the page's value.
					if (inPlace.get(node) === node.nodeValue) node.nodeValue = original;
					inPlace.delete(node);
				}
				continue;
			}
			const { inserted, original, moved } = entry;
			const anchor = inserted.find((node) => node.parentNode);
			const parent = anchor?.parentNode;
			if (!parent) continue;
			for (const node of original) parent.insertBefore(node, anchor);
			for (const node of inserted) if (!original.includes(node)) node.parentNode?.removeChild(node);
			for (const { node, parent: home, next } of moved.reverse()) home.insertBefore(node, next && next.parentNode === home ? next : null);
		}
		for (const { element, name, value } of attributes) element.setAttribute(name, value);
		applied.length = 0;
		attributes.length = 0;
		document.title = originalTitle;
		if (originalLang === null) html.removeAttribute('lang');
		else html.setAttribute('lang', originalLang);
		if (originalDir === null) html.removeAttribute('dir');
		else html.setAttribute('dir', originalDir);
	};
	const dispose = () => {
		restore();
		if (!options.translator) translator.dispose();
	};

	// What the page adds or changes, from the start: a framework may render while the first pass runs.
	observer = new MutationObserver((mutations) => {
		for (const mutation of mutations) {
			const target = mutation.target.nodeType === Node.ELEMENT_NODE ? mutation.target : mutation.target.parentElement;
			if (target instanceof Element && !translated(mutation.target)) pending.add(target);
		}
		clearTimeout(timer);
		timer = setTimeout(() => {
			const containers = [...pending].filter((element) => element.isConnected);
			pending.clear();
			serial(async () => {
				for (const container of containers) {
					if (stopped) return;
					// A run sits in a block: translate from the nearest one.
					let block = container;
					while (block.parentElement && block !== root && kind(block) !== 'block') block = block.parentElement;
					await translateRuns(block);
					await translateAttributes(block);
				}
			}).catch((error) => console.error(error));
		}, 200);
	});
	observer.observe(root, { childList: true, subtree: true, characterData: true });

	try {
		html.setAttribute('lang', translator.to);
		if (sets.rightToLeft.has(primary(translator.to))) html.setAttribute('dir', 'rtl');
		await serial(async () => {
			await translateRuns(root);
			if (document.title.trim() && !stopped) document.title = (await translator.translateTexts([collapse(originalTitle).trim()]))[0];
			await translateAttributes(root);
		});
	} catch (error) {
		// Nothing half done stays: the page as it was, the worker this call started stopped.
		dispose();
		throw error;
	}

	return { to: translator.to, restore, dispose };
}

/** The offer, in a shadow root so that the site's styles leave it alone. */
function offer({ from, to, auto, filesUrl, recordsUrl }) {
	const words = WORDS[primary(to)] ?? WORDS.en;
	let name = to;
	try {
		name = new Intl.DisplayNames([to], { type: 'language' }).of(to) ?? to;
	} catch {
		// An unknown code keeps its name.
	}
	const say = (index, values = {}) => words[index].replace('{lang}', name).replace('{pct}', values.pct ?? '');
	const host = document.createElement('div');
	host.setAttribute('data-lingojet-ui', '');
	host.setAttribute('translate', 'no');
	const shadow = host.attachShadow({ mode: 'open' });
	shadow.innerHTML = `<style>
		:host { all: initial; }
		.card { position: fixed; z-index: 2147483647; right: 16px; bottom: 16px; max-width: 340px;
			display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 12px 14px;
			background: #fff; color: #111; border-radius: 12px; box-shadow: 0 6px 24px rgba(0,0,0,.18);
			font: 14px/1.4 system-ui, -apple-system, sans-serif; }
		p { margin: 0; flex: 1 1 100%; }
		button { font: inherit; border: 0; border-radius: 8px; padding: 6px 12px; cursor: pointer; }
		.main { background: #111; color: #fff; }
		.other { background: #eee; color: #111; }
		@media (prefers-color-scheme: dark) { .card { background: #1d1d1f; color: #f5f5f7; } .main { background: #f5f5f7; color: #111; } .other { background: #333; color: #f5f5f7; } }
	</style><div class="card" role="dialog" aria-live="polite"><p></p></div>`;
	const card = /** @type {HTMLElement} */ (shadow.querySelector('.card'));
	const text = /** @type {HTMLElement} */ (shadow.querySelector('p'));
	const buttons = (...list) => {
		card.querySelectorAll('button').forEach((button) => button.remove());
		for (const [label, main, action] of list) {
			const button = document.createElement('button');
			button.className = main ? 'main' : 'other';
			button.textContent = label;
			button.addEventListener('click', action);
			card.append(button);
		}
	};
	const remember = (answer) => {
		try {
			localStorage.setItem(STORE, JSON.stringify({ to, answer }));
		} catch {
			// Storage refused (private mode): the offer comes back next time.
		}
	};
	/** @type {import('./index.d.ts').PageTranslation | null} */
	let translation = null;
	const run = async () => {
		text.textContent = say(4);
		buttons();
		try {
			translation = await translatePage({
				from,
				to,
				filesUrl,
				recordsUrl,
				onProgress: ({ index, count, loaded, total }) => {
					const pct = total ? Math.min(100, Math.round((loaded / total) * 100)) : 0;
					text.textContent = say(3, { pct: `${index}/${count} · ${pct} %` });
				}
			});
			text.textContent = say(5);
			buttons([
				say(6),
				false,
				() => {
					translation?.dispose();
					remember('no');
					host.remove();
				}
			]);
		} catch (error) {
			console.error(error);
			text.textContent = say(7);
			buttons([say(2), false, () => host.remove()]);
		}
	};
	if (auto) {
		document.body.append(host);
		run();
		return;
	}
	text.textContent = say(0);
	buttons(
		[
			say(1),
			true,
			() => {
				remember('yes');
				run();
			}
		],
		[
			say(2),
			false,
			() => {
				remember('no');
				host.remove();
			}
		]
	);
	document.body.append(host);
}

/** Run from a `<script data-lingojet>` tag. */
function start() {
	// This script's tag; the only data-lingojet tag also counts (a CDN may redirect to a pinned version).
	const tags = [...document.querySelectorAll('script[data-lingojet]')];
	const tag = tags.find((script) => /** @type {HTMLScriptElement} */ (script).src === import.meta.url) ?? (tags.length === 1 ? tags[0] : undefined);
	if (!tag || !supported()) return;
	const from = primary(tag.getAttribute('data-from') ?? document.documentElement.lang ?? '');
	const to = primary(tag.getAttribute('data-to') ?? navigator.language ?? '');
	if (!from || !to || from === to) return;
	let saved = null;
	try {
		saved = JSON.parse(localStorage.getItem(STORE) ?? 'null');
	} catch {
		saved = null;
	}
	if (saved?.to === to && saved.answer === 'no') return;
	offer({
		from,
		to,
		auto: tag.hasAttribute('data-auto') || (saved?.to === to && saved.answer === 'yes'),
		filesUrl: tag.getAttribute('data-files') ?? undefined,
		recordsUrl: tag.getAttribute('data-records') ?? undefined
	});
}

if (typeof document !== 'undefined') {
	if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
	else start();
}
