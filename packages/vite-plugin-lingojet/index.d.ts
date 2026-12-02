import type { Plugin } from 'vite';

export interface LingojetOptions {
	/** The language the site is written in, such as "fr". */
	from: string;
	/** The languages to translate it into, such as ["en", "de"] or "en,de". */
	to: string[] | string;
	/**
	 * The built site to translate. Defaults to Vite's `build.outDir`. With
	 * SvelteKit, the folder the adapter writes (`build` for adapter-static).
	 */
	dir?: string;
	/** The address of the site, such as "https://example.com", for hreflang links. */
	siteUrl?: string;
	/** The path the site is served under, if not the root, such as "/docs". */
	base?: string;
	/** The translation memory and corrections folder. Defaults to ".lingojet". */
	memory?: string;
	/** The CPU cores to use. Defaults to all. */
	threads?: number;
	/** The `lingojet` command. Defaults to "lingojet" on the PATH. */
	bin?: string;
}

export default function lingojet(options: LingojetOptions): Plugin;
