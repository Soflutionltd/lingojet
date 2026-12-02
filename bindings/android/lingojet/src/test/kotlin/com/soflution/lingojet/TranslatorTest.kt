package com.soflution.lingojet

import java.io.File
import java.util.concurrent.Executors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * The Kotlin bindings, on this machine, with the local en-fr model
 * (scripts/fetch_test_models.py); skipped without it, unless
 * LINGOJET_REQUIRE_MODELS is set.
 */
class TranslatorTest {
    private fun translator(): Translator {
        val models = File(System.getenv("LINGOJET_MODELS") ?: "../../../models", "enfr")
        val model = File(models, "model.enfr.intgemm.alphas.bin")
        val vocab = File(models, "vocab.enfr.spm").path
        if (!model.exists()) {
            if (!System.getenv("LINGOJET_REQUIRE_MODELS").isNullOrEmpty()) {
                fail("LINGOJET_REQUIRE_MODELS is set but the en-fr model is absent")
            }
            assumeTrue("the en-fr model is absent (run scripts/fetch_test_models.py)", false)
        }
        return Translator.fromFiles("en", "fr", model.path, vocab, vocab, 0u)
    }

    @Test
    fun translatesTextTextsAndHtml() {
        translator().use { translator ->
            assertEquals("en", translator.sourceLanguage())
            assertEquals("fr", translator.targetLanguage())
            assertNull(translator.pivot())
            val text = translator.translate("Hello, how are you today?")
            assertTrue(text, text.contains("Bonjour"))
            val texts = translator.translateTexts(listOf("Thank you.", "Good morning."))
            assertEquals(2, texts.size)
            assertTrue(texts.toString(), texts[0].contains("Merci"))
            val html = translator.translateHtml("<p>Read <a href=\"/about\">our story</a> today.</p>")
            assertTrue(html, html.contains("<a href=\"/about\">"))
        }
    }

    @Test
    fun translatesOffTheCallingThread() {
        translator().use { translator ->
            val pool = Executors.newSingleThreadExecutor()
            val text = pool.submit<String> { translator.translate("Thank you.") }.get()
            pool.shutdown()
            assertTrue(text, text.contains("Merci"))
        }
    }

    @Test
    fun errorsAreThrown() {
        try {
            Translator.fromFiles("en", "fr", "/no/such/model.bin", "/no/such/vocab.spm", "/no/such/vocab.spm", 1u)
            fail("a missing model must throw")
        } catch (error: LingojetException) {
            assertFalse(error.message.isNullOrEmpty())
        }
        assertFalse(lingojetKernel().isEmpty())
        assertFalse(lingojetVersion().isEmpty())
    }
}
