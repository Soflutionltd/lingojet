//! The interface the Swift and Kotlin bindings call, with the local en-fr model
//! (`scripts/fetch_test_models.py`); skipped without it, unless
//! `LINGOJET_REQUIRE_MODELS` is set.

use std::path::Path;

use lingojet_ffi::{cached_models, lingojet_kernel, lingojet_version, Translator};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/enfr");

fn translator() -> Option<std::sync::Arc<Translator>> {
    let model = format!("{DIR}/model.enfr.intgemm.alphas.bin");
    let vocab = format!("{DIR}/vocab.enfr.spm");
    if !Path::new(&model).exists() {
        assert!(
            std::env::var_os("LINGOJET_REQUIRE_MODELS").is_none_or(|value| value.is_empty()),
            "LINGOJET_REQUIRE_MODELS is set but the en-fr model is absent"
        );
        eprintln!("skipping: the en-fr model is absent (run scripts/fetch_test_models.py)");
        return None;
    }
    Some(
        Translator::from_files("en".into(), "fr".into(), model, vocab.clone(), vocab, 0)
            .expect("the model loads"),
    )
}

#[test]
fn a_translator_translates_text_texts_and_html() {
    let Some(translator) = translator() else {
        return;
    };
    assert_eq!(translator.source_language(), "en");
    assert_eq!(translator.target_language(), "fr");
    assert_eq!(translator.pivot(), None);
    let text = translator.translate("Hello, how are you today?".into());
    assert!(text.contains("Bonjour"), "{text}");
    let texts = translator.translate_texts(vec!["Thank you.".into(), "Good morning.".into()]);
    assert_eq!(texts.len(), 2);
    assert!(texts[0].contains("Merci"), "{texts:?}");
    let html = translator
        .translate_html(r#"<p>Read <a href="/about">our story</a> today.</p>"#.into())
        .expect("the HTML translates");
    assert!(html.contains(r#"<a href="/about">"#), "{html}");
    assert!(!html.contains("Read"), "{html}");
    assert!(
        html.starts_with("<p>"),
        "a fragment stays a fragment: {html}"
    );
}

#[test]
fn a_translator_moves_to_another_thread() {
    let Some(translator) = translator() else {
        return;
    };
    let text = std::thread::spawn(move || translator.translate("Thank you.".into()))
        .join()
        .expect("the thread ends");
    assert!(text.contains("Merci"), "{text}");
}

#[test]
fn errors_and_the_cache_say_what_happened() {
    let missing = Translator::from_files(
        "en".into(),
        "fr".into(),
        "/no/such/model.bin".into(),
        "/no/such/vocab.spm".into(),
        "/no/such/vocab.spm".into(),
        1,
    );
    assert!(missing.is_err());
    let empty = std::env::temp_dir().join("lingojet-ffi-no-cache");
    let _ = std::fs::remove_dir_all(&empty);
    let models = cached_models(empty.to_string_lossy().into_owned()).expect("an empty cache");
    assert!(models.is_empty());
    assert!(!lingojet_kernel().is_empty());
    assert_eq!(lingojet_version(), env!("CARGO_PKG_VERSION"));
}
