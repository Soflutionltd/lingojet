#![cfg(all(feature = "cli", not(target_arch = "wasm32")))]
//! A small site translated end to end, offline, with the local en-fr model:
//! the copies, their links, the memory and the corrections.

#[macro_use]
mod models;

use std::cell::Cell;
use std::path::{Path, PathBuf};

use lingojet::engine::{Engine, Translation};
use lingojet::site::{translate_site, SiteOptions};

const MODEL: &str = model_file!("enfr", "model.enfr.intgemm.alphas.bin");
const VOCAB: &str = model_file!("enfr", "vocab.enfr.spm");

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("dist/blog")).expect("site folder");
    dir
}

fn write(path: &Path, html: &str) {
    std::fs::write(path, html).expect("page written");
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn a_site_is_translated_once_and_corrections_win() {
    if !Path::new(MODEL).exists() || !Path::new(VOCAB).exists() {
        models::absent("the en-fr model");
        return;
    }
    let dir = folder("site-en-fr");
    let dist = dir.join("dist");
    write(
        &dist.join("index.html"),
        r#"<!doctype html><html><head><title>Home</title><link rel="stylesheet" href="style.css"><link rel="canonical" href="https://example.com/"><meta property="og:url" content="https://example.com/"></head>
<body><nav><a href="/">Home</a> <a href="/blog/">Blog</a></nav>
<p>Read <a href="/blog/first.html">our first article</a> today.</p><img src="img/logo.png" alt="Our logo"></body></html>"#,
    );
    write(
        &dist.join("blog/index.html"),
        r#"<html><body><nav><a href="/">Home</a> <a href="/blog/">Blog</a></nav><a href="first.html">Our first article</a><div style="background:url(cover.jpg)"></div></body></html>"#,
    );
    write(
        &dist.join("blog/first.html"),
        r#"<html><body script="__sveltekit_x"><nav><a href="/">Home</a> <a href="/blog/">Blog</a></nav><p>Thank you for reading.</p><img src="../img/logo.png" alt="Our logo"></body></html>"#,
    );
    let options = SiteOptions {
        dir: dist.clone(),
        from: "en".to_string(),
        to: vec!["fr".to_string()],
        site_url: Some("https://example.com".to_string()),
        base: "/".to_string(),
        memory_dir: dir.join(".lingojet"),
        remote: None,
        switch: false,
        switch_style: "names".to_string(),
        switch_flags: String::new(),
    };
    let loads = Cell::new(0);
    let load = |from: &str, to: &str| {
        assert_eq!((from, to), ("en", "fr"));
        loads.set(loads.get() + 1);
        Engine::load(MODEL, VOCAB, VOCAB).map(Translation::Direct)
    };

    let first = translate_site(&options, &load, &|_| {}).expect("first run");
    assert_eq!(first[0].pages, 3);
    assert!(first[0].translated > 0);
    assert_eq!(first[0].remembered, 0);
    assert_eq!(loads.get(), 1);

    let home = read(&dist.join("fr/index.html"));
    assert!(home.contains(r#"<html lang="fr">"#), "{home}");
    assert!(home.contains(r#"href="/fr/""#), "{home}");
    assert!(home.contains(r#"href="/fr/blog/""#), "{home}");
    assert!(home.contains(r#"href="/fr/blog/first.html""#), "{home}");
    assert!(home.contains(r#"href="../style.css""#), "{home}");
    assert!(
        home.contains(r#"rel="canonical" href="https://example.com/fr/""#),
        "{home}"
    );
    assert!(
        home.contains(r#"content="https://example.com/fr/""#),
        "{home}"
    );
    assert!(home.contains(r#"src="../img/logo.png""#), "{home}");
    assert!(
        home.contains(r#"hreflang="fr" href="https://example.com/fr/""#),
        "{home}"
    );
    let blog = read(&dist.join("fr/blog/index.html"));
    assert!(blog.contains("url(../../blog/cover.jpg)"), "{blog}");
    let article = read(&dist.join("fr/blog/first.html"));
    assert!(article.contains(r#"src="../../img/logo.png""#), "{article}");
    assert!(
        article.contains("data-sveltekit-reload"),
        "a SvelteKit page: {article}"
    );
    assert!(!home.contains("data-sveltekit-reload"), "{home}");
    let original = read(&dist.join("index.html"));
    assert!(
        original.contains(r#"hreflang="fr" href="https://example.com/fr/""#),
        "{original}"
    );
    assert!(
        original.contains("<p>Read <a"),
        "the original stays in English: {original}"
    );

    // Unchanged site: nothing to translate, the model is not even loaded.
    let second = translate_site(&options, &load, &|_| {}).expect("second run");
    assert_eq!(
        second[0].pages, 3,
        "the fr/ copies are not pages to translate"
    );
    assert_eq!(second[0].translated, 0);
    assert_eq!(second[0].remembered, first[0].fragments);
    assert_eq!(loads.get(), 1);
    assert_eq!(read(&dist.join("fr/index.html")), home);

    // A correction by hand wins, and survives the next run.
    std::fs::write(
        dir.join(".lingojet/corrections.json"),
        r#"{"fr": {"Thank you for reading.": "Merci de votre lecture !"}}"#,
    )
    .expect("corrections written");
    let third = translate_site(&options, &load, &|_| {}).expect("third run");
    assert_eq!(third[0].corrected, 1);
    assert!(read(&dist.join("fr/blog/first.html")).contains("Merci de votre lecture !"));
}

#[test]
fn bad_options_are_refused() {
    let dir = folder("site-refused");
    let options = |from: &str, to: &[&str]| SiteOptions {
        dir: dir.join("dist"),
        from: from.to_string(),
        to: to.iter().map(|lang| lang.to_string()).collect(),
        site_url: None,
        base: "/".to_string(),
        memory_dir: dir.join(".lingojet"),
        remote: None,
        switch: false,
        switch_style: "names".to_string(),
        switch_flags: String::new(),
    };
    let load = |_: &str, _: &str| -> Result<Translation, String> { Err("not called".to_string()) };
    assert!(translate_site(&options("en", &[]), &load, &|_| {}).is_err());
    assert!(translate_site(&options("en", &["en"]), &load, &|_| {}).is_err());
    assert!(translate_site(&options("en", &["../x"]), &load, &|_| {}).is_err());
    let empty = translate_site(&options("en", &["fr"]), &load, &|_| {});
    assert!(empty.is_err_and(|error| error.contains("no HTML page")));
}
