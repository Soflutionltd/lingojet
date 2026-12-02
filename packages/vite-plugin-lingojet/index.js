// Translate the built site with the `lingojet` command once the build is
// written: `lingojet site <dir> --from ... --to ...`, which writes
// <dir>/<lang>/ for each language (see the README).

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';

const LANGUAGE = /^[A-Za-z0-9_-]{1,16}$/;

/**
 * @param {import('./index.d.ts').LingojetOptions} options
 * @returns {import('vite').Plugin}
 */
export default function lingojet(options) {
	if (!options || !LANGUAGE.test(options.from ?? '')) {
		throw new Error('vite-plugin-lingojet: `from` must be a language code, such as "fr"');
	}
	const to = Array.isArray(options.to) ? options.to : String(options.to ?? '').split(',');
	const languages = to.map((lang) => String(lang).trim()).filter(Boolean);
	if (languages.length === 0 || !languages.every((lang) => LANGUAGE.test(lang))) {
		throw new Error('vite-plugin-lingojet: `to` must list language codes, such as ["en", "de"]');
	}

	/** @type {string} */
	let root = process.cwd();
	/** @type {string} */
	let outDir = 'dist';
	// Built through Vite's app builder (SvelteKit, `vite build --app`): the
	// site is written once every environment is built, by `buildApp`; else
	// once the bundle is written, by `closeBundle`.
	let appBuilder = false;
	let svelteKit = false;
	/** @type {string} */
	let viteBase = '/';

	async function translate() {
		if (!options.dir && svelteKit) {
			throw new Error(
				'vite-plugin-lingojet: set `dir` to the folder the SvelteKit adapter writes, such as "build"'
			);
		}
		const dir = resolve(root, options.dir ?? outDir);
		if (!existsSync(dir)) {
			throw new Error(`vite-plugin-lingojet: ${dir} does not exist; set \`dir\` to the built site`);
		}
		const args = ['site', dir, '--from', options.from, '--to', languages.join(',')];
		if (options.siteUrl) args.push('--site-url', options.siteUrl);
		// Vite's `base` when it is a path ('/docs/'), unless `base` is given.
		const base = options.base ?? (viteBase.startsWith('/') ? viteBase : '/');
		if (base !== '/') args.push('--base', base);
		args.push('--memory', resolve(root, options.memory ?? '.lingojet'));
		if (options.threads) args.push('--threads', String(options.threads));
		await run(options.bin ?? 'lingojet', args, root);
	}

	return {
		name: 'vite-plugin-lingojet',
		apply: 'build',
		configResolved(config) {
			root = config.root;
			outDir = resolve(config.root, config.build.outDir);
			appBuilder = Boolean(config.builder);
			viteBase = config.base;
			svelteKit = config.plugins.some((plugin) => plugin.name.startsWith('vite-plugin-sveltekit'));
		},
		buildApp: {
			order: 'post',
			async handler() {
				if (appBuilder) await translate();
			}
		},
		closeBundle: {
			order: 'post',
			sequential: true,
			async handler() {
				if (!appBuilder) await translate();
			}
		}
	};
}

/**
 * @param {string} bin
 * @param {string[]} args
 * @param {string} cwd
 * @returns {Promise<void>}
 */
function run(bin, args, cwd) {
	return new Promise((done, fail) => {
		const child = spawn(bin, args, { cwd, stdio: 'inherit' });
		child.on('error', (error) => {
			const missing = /** @type {NodeJS.ErrnoException} */ (error).code === 'ENOENT';
			fail(
				new Error(
					missing
						? `vite-plugin-lingojet: the \`${bin}\` command is not installed. Install it with:\n` +
								'  cargo install --git https://github.com/Soflutionltd/lingojet --features cli --bin lingojet'
						: `vite-plugin-lingojet: ${error.message}`
				)
			);
		});
		child.on('exit', (code, signal) => {
			if (code === 0) done();
			else fail(new Error(`vite-plugin-lingojet: lingojet failed (${signal ?? `exit code ${code}`})`));
		});
	});
}
