export interface Progress {
	/** The file being downloaded. */
	file: string;
	/** Which file it is (from 1), out of `count`. */
	index: number;
	count: number;
	/** Bytes of this file received so far. */
	loaded: number;
	/** Bytes of this file in all; `loaded` when the server does not say. */
	total: number;
}

export interface TranslatorOptions {
	/** The language of the text, such as "fr". */
	from: string;
	/** The language to translate into, such as "en". */
	to: string;
	/** Hears the download of the models (once per browser; cached after). */
	onProgress?: (progress: Progress) => void;
	/**
	 * The model list, if not Lingojet's mirror
	 * (https://lingojet-models.soflution.com/records.json).
	 */
	recordsUrl?: string;
	/**
	 * Where the model files are served, if not Lingojet's mirror
	 * (https://lingojet-models.soflution.com): a copy with the same paths.
	 */
	filesUrl?: string;
	/**
	 * How many workers translate, each on a CPU core and with its own copy of
	 * the models (about 85 MB, 160 MB through a pivot). Defaults to one per
	 * spare core, up to 4.
	 */
	workers?: number;
	/** A worker running `lingojet/src/worker.js`, if you start it yourself: the only one then. */
	worker?: Worker;
}

export interface Translator {
	readonly from: string;
	readonly to: string;
	/** The language translations go through, when no model links the two directly. */
	readonly pivot: string | null;
	/** The CPU kernel: "wasm-relaxed-simd", or "wasm-simd128" where the browser lacks relaxed SIMD. */
	readonly kernel: string;
	translate(text: string): Promise<string>;
	translateTexts(texts: string[]): Promise<string[]>;
	/** Translate HTML fragments (text with links, bold, code...), keeping the markup. */
	translateHtml(fragments: string[]): Promise<string[]>;
	/** The HTML rules the page translation follows. */
	rules(): Promise<Record<string, string[]>>;
	/** Stop the workers and free the models. */
	dispose(): void;
}

/** Whether this browser runs Lingojet (WebAssembly SIMD and Web Workers). */
export function supported(): boolean;

/** Load the translation from `from` to `to`; the first time, downloads the models (30 to 45 MB per language). */
export function createTranslator(options: TranslatorOptions): Promise<Translator>;

export interface PageOptions {
	from: string;
	to: string;
	/** See `TranslatorOptions.filesUrl`. */
	filesUrl?: string;
	/** See `TranslatorOptions.recordsUrl`. */
	recordsUrl?: string;
	/** What to translate. Defaults to `document.body`. */
	root?: Element;
	onProgress?: (progress: Progress) => void;
	/** A translator from `createTranslator`, to share it. */
	translator?: Translator;
}

export interface PageTranslation {
	readonly to: string;
	/** Put the original text back and stop following the page. */
	restore(): void;
	/** `restore`, then free the translator it started. */
	dispose(): void;
}

/** Translate a live page in place: visible part first, then the rest, then what the page adds later. */
export function translatePage(options: PageOptions): Promise<PageTranslation>;
