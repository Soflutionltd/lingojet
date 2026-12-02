"""The Python package, with the local en-fr model (scripts/fetch_test_models.py);
skipped without it, unless LINGOJET_REQUIRE_MODELS is set."""

import os
import pickle
import threading
from pathlib import Path

import pytest

import lingojet

MODELS = Path(__file__).resolve().parents[3] / "models" / "enfr"


@pytest.fixture(scope="module")
def translator():
    model = MODELS / "model.enfr.intgemm.alphas.bin"
    vocab = str(MODELS / "vocab.enfr.spm")
    if not model.exists():
        if os.environ.get("LINGOJET_REQUIRE_MODELS"):
            pytest.fail("LINGOJET_REQUIRE_MODELS is set but the en-fr model is absent")
        pytest.skip("the en-fr model is absent (run scripts/fetch_test_models.py)")
    return lingojet.Translator.from_files("en", "fr", str(model), vocab, vocab)


def test_translates_text_texts_and_html(translator):
    assert translator.source_language == "en"
    assert translator.target_language == "fr"
    assert translator.pivot is None
    assert "Bonjour" in translator.translate("Hello, how are you today?")
    texts = translator.translate_texts(["Thank you.", "Good morning."])
    assert len(texts) == 2 and "Merci" in texts[0]
    html = translator.translate_html('<p>Read <a href="/about">our story</a>.</p>')
    assert html.startswith("<p>") and '<a href="/about">' in html


def test_threads_translate_at_once(translator):
    results = []
    workers = [
        threading.Thread(target=lambda: results.append(translator.translate("Thank you.")))
        for _ in range(4)
    ]
    for worker in workers:
        worker.start()
    for worker in workers:
        worker.join()
    assert len(results) == 4 and all("Merci" in text for text in results)


def test_errors_and_the_cache(tmp_path):
    with pytest.raises(lingojet.LingojetError):
        lingojet.Translator.from_files("en", "fr", "/no/model.bin", "/no/v.spm", "/no/v.spm")
    error = pickle.loads(pickle.dumps(lingojet.LingojetError("lost")))
    assert isinstance(error, lingojet.LingojetError) and str(error) == "lost"
    assert lingojet.cached_models(str(tmp_path / "none")) == []
    assert lingojet.kernel()
    assert lingojet.__version__
