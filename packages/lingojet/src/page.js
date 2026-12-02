// Translate a live page in the visitor's browser, in place: the visible part
// first, then the rest, then whatever the page adds later. The original can
// be put back at any time.
//
// As a script tag, it offers the translation to the visitor first:
//   <script type="module" src=".../lingojet/src/page.js" data-lingojet data-from="fr"></script>
// data-from: the page's language (default: <html lang>); data-to: the
// language to translate into (default: the visitor's); data-auto: translate
// without asking; data-files: where the model files are served (a mirror of
// Mozilla's server, which refuses Chrome); data-records: the model list.
//
// From code: import { translatePage } from 'lingojet/page';

import { createTranslator, supported } from './index.js';

const STORE = 'lingojet';
const BATCH = 24;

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
	const rules = /** @type {Record<string, string[]>} */ (await translator.rules());
	const sets = Object.fromEntries(Object.entries(rules).map(([key, names]) => [key, new Set(names)]));
	/** Nodes this translation put in the page. */
	const ours = new WeakSet();
	/** Text nodes translated in place, with their translation. @type {WeakMap<Node, string>} */
	const inPlace = new WeakMap();
	/** @type {({ inserted: Node[], original: Node[] } | { texts: { node: Node, original: string }[] })[]} */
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
		const flush = () => {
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

	/**
	 * Put a translation in place of a run. Text alone is changed in its own
	 * text node, which frameworks (Svelte, React) keep updating; a run with
	 * elements is replaced by the translated nodes.
	 * @param {Node[]} run @param {string} html
	 */
	const apply = (run, html) => {
		const first = run[0];
		const parent = first.parentNode;
		if (!parent || !run.every((node) => node.parentNode === parent)) return;
		const template = document.createElement('template');
		template.innerHTML = html;
		const plainText = run.every((node) => node.nodeType !== Node.ELEMENT_NODE);
		const textOnly = [...template.content.childNodes].every((node) => node.nodeType === Node.TEXT_NODE);
		if (plainText && textOnly) {
			const texts = run.filter((node) => node.nodeType === Node.TEXT_NODE);
			const entry = { texts: texts.map((node) => ({ node, original: node.nodeValue ?? '' })) };
			texts.forEach((node, index) => {
				node.nodeValue = index === 0 ? (template.content.textContent ?? '') : '';
				inPlace.set(node, node.nodeValue);
			});
			applied.push(entry);
			return;
		}
		const inserted = [...template.content.childNodes];
		for (const node of inserted) {
			ours.add(node);
			if (node instanceof Element) node.querySelectorAll('*').forEach((inner) => ours.add(inner));
		}
		parent.insertBefore(template.content, first);
		for (const node of run) parent.removeChild(node);
		applied.push({ inserted, original: run });
	};

	/** Translate the runs under `container`, the visible ones first. @param {Element} container */
	const translateRuns = async (container) => {
		const found = runs(container, []);
		found.sort((a, b) => Number(visible(b)) - Number(visible(a)));
		for (let start = 0; start < found.length; start += BATCH) {
			const batch = found.slice(start, start + BATCH).map((run) => ({ run, fragment: run.map(serialize).join('') }));
			const missing = [...new Set(batch.map(({ fragment }) => fragment).filter((fragment) => !memo.has(fragment)))];
			if (missing.length) {
				const translated = await translator.translateHtml(missing);
				missing.forEach((fragment, index) => memo.set(fragment, translated[index]));
			}
			for (const { run, fragment } of batch) apply(run, /** @type {string} */ (memo.get(fragment)));
			// Its own changes are not news to the observer.
			observer?.takeRecords();
		}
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
		fresh.forEach((entry, index) => {
			attributes.push(entry);
			entry.element.setAttribute(entry.name, translated[index]);
		});
		observer?.takeRecords();
	};

	html.setAttribute('lang', translator.to);
	if (sets.rightToLeft.has(primary(translator.to))) html.setAttribute('dir', 'rtl');
	await translateRuns(root);
	if (document.title.trim()) document.title = (await translator.translateTexts([collapse(originalTitle).trim()]))[0];
	await translateAttributes(root);

	// What the page adds or changes later.
	/** @type {Set<Element>} */
	const pending = new Set();
	let timer = 0;
	observer = new MutationObserver((mutations) => {
		for (const mutation of mutations) {
			const target = mutation.target.nodeType === Node.ELEMENT_NODE ? mutation.target : mutation.target.parentElement;
			if (target instanceof Element && !translated(mutation.target)) pending.add(target);
		}
		clearTimeout(timer);
		timer = setTimeout(async () => {
			const containers = [...pending].filter((element) => element.isConnected);
			pending.clear();
			for (const container of containers) {
				// A run sits in a block: translate from the nearest one.
				let block = container;
				while (block.parentElement && block !== root && kind(block) !== 'block') block = block.parentElement;
				await translateRuns(block);
				await translateAttributes(block);
			}
		}, 200);
	});
	observer.observe(root, { childList: true, subtree: true, characterData: true });

	return {
		to: translator.to,
		restore() {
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
				const { inserted, original } = entry;
				const anchor = inserted.find((node) => node.parentNode);
				const parent = anchor?.parentNode;
				if (!parent) continue;
				for (const node of original) parent.insertBefore(node, anchor);
				for (const node of inserted) node.parentNode?.removeChild(node);
			}
			for (const { element, name, value } of attributes) element.setAttribute(name, value);
			applied.length = 0;
			attributes.length = 0;
			document.title = originalTitle;
			if (originalLang === null) html.removeAttribute('lang');
			else html.setAttribute('lang', originalLang);
			if (originalDir === null) html.removeAttribute('dir');
			else html.setAttribute('dir', originalDir);
		},
		dispose() {
			this.restore();
			if (!options.translator) translator.dispose();
		}
	};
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
				onProgress: ({ loaded, total }) => {
					text.textContent = say(3, { pct: total ? `${Math.round((loaded / total) * 100)} %` : '' });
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
	const tag = [...document.querySelectorAll('script[data-lingojet]')].find(
		(script) => /** @type {HTMLScriptElement} */ (script).src === import.meta.url
	);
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
