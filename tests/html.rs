#![cfg(all(feature = "html", not(target_arch = "wasm32")))]
//! HTML translation on real models: the words are the model's own
//! translation of the plain text, and the markup goes back around them.

#[macro_use]
mod models;

use std::collections::HashMap;

use lingojet::engine::{Engine, Translation};
use lingojet::html::{translate_fragments, translate_html, translate_page, Page};

fn load(pair: &str, model: &str, vocab: &str) -> Option<Engine> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/models/");
    let (model, vocab) = (
        format!("{dir}{pair}/{model}"),
        format!("{dir}{pair}/{vocab}"),
    );
    if !std::path::Path::new(&model).exists() || !std::path::Path::new(&vocab).exists() {
        models::absent(&format!("the {pair} model"));
        return None;
    }
    Some(Engine::load(&model, &vocab, &vocab).expect("engine loads"))
}

fn en_fr() -> Option<Translation> {
    load("enfr", "model.enfr.intgemm.alphas.bin", "vocab.enfr.spm").map(Translation::Direct)
}

fn fr_ru() -> Option<Translation> {
    Some(Translation::Pivot {
        pivot: "en".to_string(),
        first: load("fren", "model.fren.intgemm.alphas.bin", "vocab.fren.spm")?,
        second: load("enru", "model.enru.intgemm.alphas.bin", "vocab.enru.spm")?,
    })
}

/// The text of an HTML fragment, tags dropped, entities read.
fn text_of(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn one(translation: &Translation, fragment: &str) -> String {
    translate_fragments(translation, &[fragment]).remove(0)
}

#[test]
fn plain_text_is_the_engine_translation() {
    let Some(translation) = en_fr() else { return };
    let text = "The weather is nice today. It only takes a minute.";
    assert_eq!(one(&translation, text), translation.translate_long(text));
}

#[test]
fn a_link_inside_a_sentence_keeps_its_place_and_attributes() {
    let Some(translation) = en_fr() else { return };
    let out = one(
        &translation,
        r#"Please read <a href="/terms" class="link">our terms of service</a> before you sign up."#,
    );
    assert_eq!(
        text_of(&out),
        translation.translate_long("Please read our terms of service before you sign up.")
    );
    let open = out
        .find(r#"<a href="/terms" class="link">"#)
        .expect("the link is kept");
    let close = out.find("</a>").expect("the link is closed");
    let linked = &out[open..close];
    assert!(linked.contains("conditions"), "{out}");
    assert!(!out[close..].contains("conditions"), "{out}");
}

#[test]
fn nested_elements_stay_nested() {
    let Some(translation) = en_fr() else { return };
    let out = one(
        &translation,
        "Delivery is <strong>free <em>for everyone</em></strong> today.",
    );
    let strong = out.find("<strong>").expect("strong");
    let em = out.find("<em>").expect("em");
    let em_end = out.find("</em>").expect("em closed");
    let strong_end = out.find("</strong>").expect("strong closed");
    assert!(strong < em && em < em_end && em_end < strong_end, "{out}");
    assert_eq!(
        text_of(&out),
        translation.translate_long("Delivery is free for everyone today.")
    );
}

#[test]
fn code_and_words_not_to_translate_are_kept() {
    let Some(translation) = en_fr() else { return };
    let out = one(
        &translation,
        r#"Run <code>npm install lingojet</code> to start the <span class="notranslate">Lingojet</span> engine."#,
    );
    assert!(out.contains("<code>npm install lingojet</code>"), "{out}");
    assert!(
        out.contains(r#"<span class="notranslate">Lingojet</span>"#),
        "{out}"
    );
    assert_eq!(out.matches("npm install").count(), 1, "{out}");
    assert_eq!(out.matches("Lingojet").count(), 1, "{out}");
}

#[test]
fn a_page_keeps_what_is_not_text_and_translates_attributes() {
    let Some(translation) = en_fr() else { return };
    let html = r#"<!doctype html><html lang="en"><head><title>Our pricing</title>
<meta name="description" content="Simple plans for every team."><script>var x = "hello";</script></head>
<body><h1>Welcome</h1><pre>do not translate me</pre><p translate="no">Keep this</p>
<img src="cat.png" alt="A happy cat"><input type="submit" value="Send message">
<style>p { color: red }</style></body></html>"#;
    let out = translate_page(&translation, html, "fr").expect("translated");
    assert!(out.contains(r#"<html lang="fr">"#), "{out}");
    assert!(out.contains(r#"var x = "hello";"#), "{out}");
    assert!(out.contains("<pre>do not translate me</pre>"), "{out}");
    assert!(out.contains(r#"<p translate="no">Keep this</p>"#), "{out}");
    assert!(out.contains("p { color: red }"), "{out}");
    assert!(
        out.contains(&format!(
            "<title>{}</title>",
            translation.translate_long("Our pricing")
        )),
        "{out}"
    );
    assert!(out.contains(&format!(
        r#"content="{}""#,
        translation.translate_long("Simple plans for every team.")
    )));
    assert!(
        out.contains(&format!(
            r#"alt="{}""#,
            translation.translate_long("A happy cat")
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            r#"value="{}""#,
            translation.translate_long("Send message")
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "<h1>{}</h1>",
            translation.translate_long("Welcome")
        )),
        "{out}"
    );
}

#[test]
fn a_page_needs_every_unit_translated() {
    let page = Page::parse("<p>Hello <b>world</b>.</p><img alt=\"A cat\">");
    assert_eq!(
        page.units(),
        vec!["Hello <b>world</b>.".to_string(), "A cat".to_string()]
    );
    let partial: HashMap<String, String> = HashMap::from([(
        "Hello <b>world</b>.".to_string(),
        "Bonjour <b>le monde</b>.".to_string(),
    )]);
    assert!(page.translate(&partial, "fr").is_err());
}

#[test]
fn a_pivot_carries_the_markup_through_both_models() {
    let Some(translation) = fr_ru() else { return };
    let out = one(
        &translation,
        r#"Lisez <a href="/cgv">nos conditions générales</a> avant de commander."#,
    );
    assert!(
        out.contains(r#"<a href="/cgv">"#) && out.contains("</a>"),
        "{out}"
    );
    assert_eq!(
        text_of(&out),
        translation.translate_long("Lisez nos conditions générales avant de commander.")
    );
}

#[test]
fn rare_characters_come_out_whole() {
    let Some(translation) = en_fr() else { return };
    let out = one(&translation, "It only takes a <b>minute</b>.");
    assert!(!out.contains("<0x"), "{out}");
    assert!(out.starts_with("Ça"), "{out}");
}

#[test]
fn an_element_kept_whole_comes_out_once_even_holding_sentences() {
    let Some(translation) = en_fr() else { return };
    for fragment in [
        r#"Use <code>git commit -m "Fix bug. Add test."</code> to save your work."#,
        r#"Contact <span translate="no">Acme Corp. Ltd. Europe</span> for help today."#,
        r#"Hello. <code>Ok! Done. Yes?</code>"#,
    ] {
        let out = one(&translation, fragment);
        let tag = if fragment.contains("<code>") {
            "<code>"
        } else {
            "<span"
        };
        assert_eq!(out.matches(tag).count(), 1, "{fragment}\n{out}");
    }
}

#[test]
fn no_inline_element_is_lost_when_the_translation_reorders_words() {
    let Some(translation) = en_fr() else { return };
    let fragment =
        "The <b>quick</b> <i>brown</i> <u>fox</u> <s>jumps</s> over the <mark>lazy</mark> dog.";
    let out = one(&translation, fragment);
    for tag in ["<b>", "<i>", "<u>", "<s>", "<mark>"] {
        assert!(out.contains(tag), "{tag} lost: {out}");
    }
    assert_eq!(
        text_of(&out),
        translation.translate_long("The quick brown fox jumps over the lazy dog.")
    );
    let out = one(
        &translation,
        r#"Buy the <a href="/red">red</a> <a href="/car">car</a> now."#,
    );
    assert!(
        out.contains(r#"<a href="/red">"#) && out.contains(r#"<a href="/car">"#),
        "{out}"
    );
    assert_eq!(
        text_of(&out),
        translation.translate_long("Buy the red car now.")
    );
}

#[test]
fn links_side_by_side_and_menus_are_translated_link_by_link() {
    let Some(translation) = en_fr() else { return };
    let out = one(&translation, r#"<a href="../x">up</a><a href="/">Home</a>"#);
    assert_eq!(out.matches("<a ").count(), 2, "{out}");
    assert!(
        out.ends_with(&format!(
            r#"<a href="/">{}</a>"#,
            translation.translate_long("Home")
        )),
        "{out}"
    );
    let menu = r#"<a href="/about">About us</a> <a href="/blog">Blog</a> <a href="/jobs">Jobs</a>"#;
    let out = one(&translation, menu);
    let expected = ["About us", "Blog", "Jobs"]
        .iter()
        .zip(["/about", "/blog", "/jobs"])
        .map(|(text, href)| {
            format!(
                r#"<a href="{href}">{}</a>"#,
                translation.translate_long(text)
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(out, expected);
}

#[test]
fn a_line_break_inside_a_link_ends_the_sentence() {
    let Some(translation) = en_fr() else { return };
    let out = one(
        &translation,
        r#"<a href="/x">First line<br>Second line</a>"#,
    );
    assert_eq!(
        out,
        format!(
            r#"<a href="/x">{}<br>{}</a>"#,
            translation.translate_long("First line"),
            translation.translate_long("Second line")
        )
    );
}

#[test]
fn elements_without_text_keep_their_spaces() {
    let Some(translation) = en_fr() else { return };
    let out = one(
        &translation,
        r#"See <a href="/p"><img src="p.png"></a> now."#,
    );
    assert!(
        out.contains(r#" <a href="/p"><img src="p.png"></a> "#),
        "{out}"
    );
    let out = one(&translation, r#"Your name <input name="n">"#);
    assert!(out.ends_with(r#" <input name="n">"#), "{out}");
}

#[test]
fn deep_nesting_stays_fast() {
    let depth = 5_000;
    let html = format!(
        "<p>{}text{}</p>",
        "<span>".repeat(depth),
        "</span>".repeat(depth)
    );
    let started = std::time::Instant::now();
    let units = Page::parse(&html).units();
    assert_eq!(units.len(), 1);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn a_fragment_stays_a_fragment_and_a_page_a_page() {
    let Some(translation) = en_fr() else { return };
    let fragment = translate_html(
        &translation,
        r#"<p>Read <a href="/about">our story</a>.</p><ul><li>Thank you.</li></ul>"#,
        "fr",
    )
    .expect("translated");
    assert!(fragment.starts_with("<p>"), "{fragment}");
    assert!(
        !fragment.contains("<html") && !fragment.contains("<body"),
        "{fragment}"
    );
    assert!(fragment.contains(r#"<a href="/about">"#), "{fragment}");
    assert!(fragment.contains("<li>"), "{fragment}");
    let page = translate_html(
        &translation,
        "<html><body><p>Thank you.</p></body></html>",
        "fr",
    )
    .expect("translated");
    assert!(page.contains(r#"<html lang="fr">"#), "{page}");
}

#[test]
fn a_fragment_keeps_all_it_holds() {
    let Some(translation) = en_fr() else { return };
    let header = translate_html(&translation, "<header><h1>Thank you.</h1></header>", "fr")
        .expect("translated");
    assert!(
        header.starts_with("<header><h1>"),
        "a <header> is not a <head>: {header}"
    );
    assert!(header.contains("Merci"), "{header}");
    let styled = translate_html(
        &translation,
        "<style>p { color: red }</style><!-- a note --><script>var x = \"<body>\";</script><p data-x=\"<body\">Thank you.</p>",
        "fr",
    )
    .expect("translated");
    assert!(
        styled.starts_with("<style>p { color: red }</style><!-- a note --><script>"),
        "{styled}"
    );
    assert!(
        !styled.contains("<html") && styled.contains("Merci"),
        "{styled}"
    );
    let row =
        translate_html(&translation, "<tr><td>Thank you.</td></tr>", "fr").expect("translated");
    assert!(
        row.starts_with("<tr><td>") && row.contains("Merci"),
        "{row}"
    );
    let cell = translate_html(&translation, "<td>Thank you.</td>", "fr").expect("translated");
    assert!(
        cell.starts_with("<td>") && cell.ends_with("</td>"),
        "{cell}"
    );
    let text = translate_html(&translation, "Thank you.", "fr").expect("translated");
    assert!(text.contains("Merci") && !text.contains('<'), "{text}");
    // A page is a page wherever its <body> is, multibyte text before it included.
    let long = format!(
        "<!-- {} --><html><body><p>Thank you.</p></body></html>",
        "é".repeat(700)
    );
    let page = translate_html(&translation, &long, "fr").expect("translated");
    assert!(page.contains(r#"<html lang="fr">"#), "{page}");
}
