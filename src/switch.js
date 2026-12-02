// Lingojet language switch, written next to a site's translated copies by
// `lingojet site` (the configuration below is filled in then). On every page,
// original and translated:
// - a visitor whose browser asks for one of the site's languages, arriving on
//   the original site with no choice made yet, goes straight to the same page
//   in that language; robots never do, so that search engines see every page;
// - a switch, always shown, leads to the same page in each language (or to
//   the home page of a language the page has no copy in), and remembers the
//   choice (the visitor is then never redirected again): in a cookie for the
//   domain the original and its copies share, and in each site's own storage,
//   the choice going along in the address (?lingojet_lang=) from one to another.
// The switch shows language names (default), flags, or both, as set by
// `lingojet site --switch-style`, or on the tag of a page:
//   <script src=".../lingojet-switch.js" data-style="names|flags|both"></script>
// --switch-flags or data-flags="en:us,pt:br" pick the country of a flag;
// data-auto="off" keeps the switch without the redirect.
(() => {
	const CONFIG = /*LINGOJET_CONFIG*/ { from: 'fr', languages: ['fr', 'en'], origin: 'https://example.com', target: 'https://{lang}.example.com', style: 'names', flags: '', pages: null } /*END*/;
	const STORE = 'lingojet_lang';
	const ROBOT = /bot|crawl|spider|slurp|mediapartners|facebookexternalhit|embedly|preview|headless|lighthouse/i;
	const FLAG_OF = {
		en: 'gb', fr: 'fr', de: 'de', es: 'es', it: 'it', pt: 'pt', nl: 'nl', pl: 'pl', ru: 'ru', uk: 'ua',
		ja: 'jp', zh: 'cn', ko: 'kr', ar: 'sa', tr: 'tr', sv: 'se', da: 'dk', nb: 'no', nn: 'no', fi: 'fi',
		cs: 'cz', sk: 'sk', hu: 'hu', ro: 'ro', bg: 'bg', el: 'gr', he: 'il', fa: 'ir', hi: 'in', id: 'id',
		vi: 'vn', th: 'th', ms: 'my', et: 'ee', lv: 'lv', lt: 'lt', sl: 'si', hr: 'hr', sr: 'rs', bs: 'ba',
		sq: 'al', is: 'is', ca: 'es', eu: 'es', gl: 'es', af: 'za', az: 'az', be: 'by', bn: 'bd', gu: 'in',
		kn: 'in', ml: 'in', mr: 'in', ta: 'in', te: 'in', tl: 'ph', ug: 'cn', ur: 'pk'
	};

	const tag = document.currentScript;
	const styles = ['names', 'flags', 'both'];
	const style = [tag?.dataset.style, CONFIG.style].find((value) => styles.includes(value ?? '')) ?? 'names';
	const auto = tag?.dataset.auto !== 'off';
	for (const pair of `${CONFIG.flags ?? ''},${tag?.dataset.flags ?? ''}`.split(',')) {
		const [lang, country] = pair.split(':').map((part) => part?.trim().toLowerCase());
		if (lang && /^[a-z]{2}$/.test(country ?? '')) FLAG_OF[lang] = country;
	}

	const base = (lang) => CONFIG.target.replace('{lang}', lang).replace(/\/+$/, '');
	const home = CONFIG.origin.replace(/\/+$/, '');
	const primary = (lang) => String(lang).toLowerCase().split(/[-_]/)[0];

	/** A path as a page's identity: no query or fragment, decoded, no trailing slash. */
	const keyOf = (path) => {
		let bare = path.split(/[?#]/)[0];
		try {
			bare = decodeURI(bare);
		} catch {
			// A malformed escape stays as written.
		}
		return bare.replace(/\/+$/, '') || '/';
	};
	/** The path of a page's copies (with its query and fragment), or null for a page with none. */
	const copyPath = (path) => {
		if (!CONFIG.pages) return path;
		const found = CONFIG.pages[keyOf(path)];
		return found === undefined ? null : found + path.slice(path.split(/[?#]/)[0].length);
	};

	/** The language of this page, and its path as on the original site. */
	const here = () => {
		const url = location.href;
		for (const lang of CONFIG.languages) {
			if (lang === CONFIG.from) continue;
			const root = base(lang);
			if (url === root || url.startsWith(`${root}/`)) return { lang, path: url.slice(root.length) || '/' };
		}
		if (url === home || url.startsWith(`${home}/`)) return { lang: CONFIG.from, path: url.slice(home.length) || '/' };
		return null;
	};
	const addressOf = (lang, path) => {
		if (lang === CONFIG.from) return home + path;
		return base(lang) + (copyPath(path) ?? '/');
	};

	// The choice, kept for the whole site: a cookie on the domain the original and its copies share.
	const shared = () => {
		const hosts = [new URL(home).hostname, ...CONFIG.languages.filter((l) => l !== CONFIG.from).map((l) => new URL(base(l)).hostname)];
		const parts = hosts.map((host) => host.split('.').reverse());
		const common = [];
		for (let i = 0; parts.every((p) => p[i] !== undefined && p[i] === parts[0][i]); i++) common.push(parts[0][i]);
		return common.length >= 2 ? common.reverse().join('.') : '';
	};
	const remembered = () => {
		const cookie = document.cookie.split('; ').find((c) => c.startsWith(`${STORE}=`));
		if (cookie) return decodeURIComponent(cookie.slice(STORE.length + 1));
		try {
			return localStorage.getItem(STORE);
		} catch {
			return null;
		}
	};
	const remember = (lang) => {
		const domain = shared();
		document.cookie = `${STORE}=${encodeURIComponent(lang)}; Path=/; Max-Age=31536000; SameSite=Lax${domain ? `; Domain=${domain}` : ''}`;
		try {
			localStorage.setItem(STORE, lang);
		} catch {
			// Storage refused: the cookie alone keeps the choice.
		}
	};
	/** An address in another language, carrying the choice when no cookie can. */
	const carrying = (address, lang) => {
		const url = new URL(address);
		// Also with a shared domain: a browser refuses a cookie for a public suffix (pages.dev, github.io).
		if (url.host !== location.host) url.searchParams.set(STORE, lang);
		return url.href;
	};

	// A choice brought along in the address: kept, and taken out of the address.
	const params = new URLSearchParams(location.search);
	const brought = params.get(STORE);
	if (brought !== null) {
		if (CONFIG.languages.includes(brought)) remember(brought);
		params.delete(STORE);
		const query = params.toString();
		history.replaceState(history.state, '', location.pathname + (query ? `?${query}` : '') + location.hash);
	}

	const page = here();
	if (!page) return;

	// A visitor from the original site with no choice made: their browser's language, if the site has it.
	if (auto && page.lang === CONFIG.from && remembered() === null && !ROBOT.test(navigator.userAgent) && !navigator.webdriver) {
		const wanted = (navigator.languages?.length ? navigator.languages : [navigator.language]).map(primary);
		const first = wanted.find((lang) => CONFIG.languages.includes(lang));
		if (first && first !== CONFIG.from && copyPath(page.path) !== null) {
			remember(first);
			location.replace(carrying(addressOf(first, page.path), first));
			return;
		}
	}

	const label = (lang) => {
		let name = lang;
		try {
			name = new Intl.DisplayNames([lang], { type: 'language' }).of(lang) ?? lang;
		} catch {
			// An unknown code keeps its code.
		}
		name = name.charAt(0).toLocaleUpperCase(lang) + name.slice(1);
		const country = FLAG_OF[lang];
		const flag = country ? String.fromCodePoint(...[...country.toUpperCase()].map((c) => 0x1f1a5 + c.charCodeAt(0))) : '';
		return { name, flag: style === 'names' ? '' : flag, text: style === 'flags' && flag ? '' : name };
	};

	const show = () => {
		const host = document.createElement('div');
		host.setAttribute('translate', 'no');
		host.setAttribute('data-lingojet-ui', '');
		const shadow = host.attachShadow({ mode: 'open' });
		shadow.innerHTML = `<style>
			:host { all: initial; }
			nav { position: fixed; z-index: 2147483646; left: 12px; bottom: 12px; display: flex; gap: 2px; padding: 4px;
				background: rgba(255,255,255,.92); border-radius: 999px; box-shadow: 0 2px 12px rgba(0,0,0,.15);
				font: 13px/1 system-ui, -apple-system, sans-serif; backdrop-filter: blur(8px); }
			a { display: inline-flex; align-items: center; gap: 4px; padding: 6px 10px; border-radius: 999px; color: #222; text-decoration: none; }
			a:hover { background: rgba(0,0,0,.06); }
			a[aria-current="true"] { background: #111; color: #fff; }
			.flag { font-size: 16px; }
			@media (prefers-color-scheme: dark) { nav { background: rgba(30,30,32,.92); } a { color: #eee; } a:hover { background: rgba(255,255,255,.08); } a[aria-current="true"] { background: #f5f5f7; color: #111; } }
		</style><nav aria-label="Language"></nav>`;
		const nav = shadow.querySelector('nav');
		for (const lang of CONFIG.languages) {
			const { name, flag, text } = label(lang);
			const link = document.createElement('a');
			link.href = carrying(addressOf(lang, page.path), lang);
			link.hreflang = lang;
			link.lang = lang;
			link.title = name;
			link.setAttribute('aria-label', name);
			if (lang === page.lang) link.setAttribute('aria-current', 'true');
			if (flag) {
				const span = document.createElement('span');
				span.className = 'flag';
				span.textContent = flag;
				span.setAttribute('aria-hidden', 'true');
				link.append(span);
			}
			if (text) link.append(document.createTextNode(text));
			link.addEventListener('click', () => remember(lang));
			nav.append(link);
		}
		document.body.append(host);
	};
	if (document.body) show();
	else document.addEventListener('DOMContentLoaded', show, { once: true });
})();
