// The Node package, with the local en-fr model (scripts/fetch_test_models.py);
// skipped without it, unless LINGOJET_REQUIRE_MODELS is set.
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const { Translator, cachedModels, kernel, version } = createRequire(import.meta.url)('../index.js')
const models = fileURLToPath(new URL('../../../models/enfr/', import.meta.url))
const model = join(models, 'model.enfr.intgemm.alphas.bin')
const vocab = join(models, 'vocab.enfr.spm')
const absent = !existsSync(model)
if (absent && process.env.LINGOJET_REQUIRE_MODELS) {
	throw new Error('LINGOJET_REQUIRE_MODELS is set but the en-fr model is absent')
}

test('translates text, texts and HTML', { skip: absent && 'the en-fr model is absent' }, async () => {
	const translator = await Translator.fromFiles('en', 'fr', model, vocab, vocab)
	assert.equal(translator.sourceLanguage, 'en')
	assert.equal(translator.targetLanguage, 'fr')
	assert.equal(translator.pivot, null)
	assert.match(await translator.translate('Hello, how are you today?'), /Bonjour/)
	const texts = await translator.translateTexts(['Thank you.', 'Good morning.'])
	assert.equal(texts.length, 2)
	assert.match(texts[0], /Merci/)
	const html = await translator.translateHtml('<p>Read <a href="/about">our story</a>.</p>')
	assert.ok(html.startsWith('<p>') && html.includes('<a href="/about">'), html)
})

test('translations run at once, off the event loop', { skip: absent && 'the en-fr model is absent' }, async () => {
	const translator = await Translator.fromFiles('en', 'fr', model, vocab, vocab)
	let ticks = 0
	const timer = setInterval(() => ticks++, 1)
	const results = await Promise.all(Array.from({ length: 4 }, () => translator.translate('Thank you.')))
	clearInterval(timer)
	assert.ok(results.every((text) => text.includes('Merci')), results.join(' | '))
	assert.ok(ticks > 0, 'the event loop kept running')
})

test('errors reject, the cache and the kernel answer', async () => {
	await assert.rejects(Translator.fromFiles('en', 'fr', '/no/model.bin', '/no/v.spm', '/no/v.spm'))
	assert.deepEqual(cachedModels(join(mkdtempSync(join(tmpdir(), 'lingojet-')), 'none')), [])
	assert.ok(kernel())
	assert.ok(version())
})
