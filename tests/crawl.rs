#![cfg(all(feature = "cli", not(target_arch = "wasm32")))]
//! A live site, served by a tiny local server, read from its address and
//! translated into a standalone copy, with the local en-fr model.

#[macro_use]
mod models;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use lingojet::crawl::{crawl, Fetched};
use lingojet::engine::{Engine, Translation};
use lingojet::site::{translate_site, Remote, SiteOptions};

const MODEL: &str = model_file!("enfr", "model.enfr.intgemm.alphas.bin");
const VOCAB: &str = model_file!("enfr", "vocab.enfr.spm");

/// The site: path, content type, body.
fn site() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "/robots.txt",
            "text/plain",
            "User-agent: *\nDisallow: /private/\n",
        ),
        (
            "/sitemap.xml",
            "application/xml",
            "<urlset><url><loc>http://HOST/hidden-but-listed</loc></url></urlset>",
        ),
        (
            "/",
            "text/html; charset=utf-8",
            r#"<!doctype html><html lang="en"><head><title>Welcome</title><link rel="stylesheet" href="/wp-content/style.css"><link rel="canonical" href="http://HOST/"></head>
<body><nav><a href="/">Home</a> <a href="/about">About us</a> <a href="/blog/first-post/">Blog</a> <a href="/private/admin">Admin</a> <a href="/old-about">Old</a> <a href="/broken">Broken</a> <a href="https://elsewhere.example/">Partner</a></nav>
<p>Read <a href="/about#team">our story</a> today.</p><img src="/wp-content/uploads/logo.png" alt="Our logo"><a href="/wp-content/guide.pdf">Guide</a></body></html>"#,
        ),
        (
            "/about",
            "text/html",
            r#"<html><body><h1>About us</h1><p>We make good tools.</p><a href="blog/first-post/">Our first post</a></body></html>"#,
        ),
        (
            "/blog/first-post/",
            "text/html",
            r#"<html><body><h1>Our first post</h1><img src="../../wp-content/uploads/photo.jpg" alt="A photo"></body></html>"#,
        ),
        (
            "/hidden-but-listed",
            "text/html",
            r#"<html><body><p>Thank you for reading.</p></body></html>"#,
        ),
        (
            "/private/admin",
            "text/html",
            "<html><body><p>Secret page.</p></body></html>",
        ),
        ("/wp-content/guide.pdf", "application/pdf", "%PDF"),
        ("/old-about", "REDIRECT", "/about"),
        ("/broken", "ERROR", ""),
    ]
}

/// Serve the site on a free local port until the test ends; returns its origin.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let origin = format!("http://{}", listener.local_addr().expect("its address"));
    let host = origin.trim_start_matches("http://").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().expect("the stream"));
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .split('?')
                .next()
                .unwrap_or("/")
                .to_string();
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            let response = match site().into_iter().find(|(p, _, _)| *p == path) {
                Some((_, "REDIRECT", location)) => format!(
                    "HTTP/1.1 301 Moved Permanently\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
                Some((_, "ERROR", _)) => {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                }
                Some((_, kind, body)) => {
                    let body = body.replace("HOST", &host);
                    format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                }
                None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_string(),
            };
            let _ = stream.write_all(response.as_bytes());
        }
    });
    origin
}

fn get(url: &str) -> Result<Option<Fetched>, String> {
    match ureq::get(url).call() {
        Ok(response) => {
            let url = response.get_url().to_string();
            let content_type = response.content_type().to_string();
            let body = response.into_string().map_err(|error| error.to_string())?;
            Ok(Some(Fetched {
                url,
                content_type,
                body,
            }))
        }
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn a_live_site_is_read_and_translated_into_a_standalone_copy() {
    if !Path::new(MODEL).exists() || !Path::new(VOCAB).exists() {
        models::absent("the en-fr model");
        return;
    }
    let origin = serve();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("crawl-site");
    let _ = std::fs::remove_dir_all(&dir);
    let source = dir.join("source");
    let crawled =
        crawl(&format!("{origin}/"), 100, &source, &get, &|_| {}).expect("the site is read");

    // Every page linked or listed, never the private one, never a PDF or another site.
    let paths: Vec<&str> = crawled.pages.values().map(String::as_str).collect();
    assert_eq!(paths.len(), 4, "{paths:?}");
    for wanted in ["/", "/about", "/blog/first-post/", "/hidden-but-listed"] {
        assert!(paths.contains(&wanted), "{wanted} read: {paths:?}");
    }
    assert!(crawled.pages.contains_key("blog/first-post/index.html"));
    assert!(crawled.pages.contains_key("about/index.html"));
    // An address that redirects is the page it leads to; a page in error is skipped.
    assert_eq!(
        crawled.aliases.get("/old-about").map(String::as_str),
        Some("/about"),
        "{:?}",
        crawled.aliases
    );

    let options = SiteOptions {
        dir: source,
        from: "en".to_string(),
        to: vec!["fr".to_string()],
        site_url: None,
        base: "/".to_string(),
        memory_dir: dir.join(".lingojet"),
        remote: Some(Remote {
            origin: crawled.origin.clone(),
            target: "https://{lang}.example.test".to_string(),
            pages: crawled.pages,
            aliases: crawled.aliases,
            former: crawled.former,
            out: dir.join("out"),
        }),
        switch: true,
        switch_style: "both".to_string(),
        switch_flags: "en:us".to_string(),
    };
    let load = |_: &str, _: &str| Engine::load(MODEL, VOCAB, VOCAB).map(Translation::Direct);
    let reports = translate_site(&options, &load, &|_| {}).expect("the site is translated");
    assert_eq!(reports[0].pages, 4);

    let home = read(&dir.join("out/fr/index.html"));
    assert!(home.contains(r#"<html lang="fr">"#), "{home}");
    // Links to pages read lead to the copy, with their fragment.
    assert!(
        home.contains(r#"href="https://fr.example.test/about#team""#),
        "{home}"
    );
    assert!(
        home.contains(r#"href="https://fr.example.test/blog/first-post/""#),
        "{home}"
    );
    assert!(
        !home.contains("/old-about"),
        "the redirect leads to the copy of its page: {home}"
    );
    assert!(
        home.contains(&format!(r#"href="{origin}/broken""#)),
        "{home}"
    );
    // Images, styles, files and pages not read stay on the site; other sites are left alone.
    assert!(
        home.contains(&format!(r#"src="{origin}/wp-content/uploads/logo.png""#)),
        "{home}"
    );
    assert!(
        home.contains(&format!(r#"href="{origin}/wp-content/style.css""#)),
        "{home}"
    );
    assert!(
        home.contains(&format!(r#"href="{origin}/wp-content/guide.pdf""#)),
        "{home}"
    );
    assert!(
        home.contains(&format!(r#"href="{origin}/private/admin""#)),
        "{home}"
    );
    assert!(
        home.contains(r#"href="https://elsewhere.example/""#),
        "{home}"
    );
    // The copy names itself, and every language of the page.
    assert!(
        home.contains(r#"rel="canonical" href="https://fr.example.test/""#),
        "{home}"
    );
    assert!(
        home.contains(&format!(r#"hreflang="en" href="{origin}/""#)),
        "{home}"
    );
    assert!(
        home.contains(r#"hreflang="fr" href="https://fr.example.test/""#),
        "{home}"
    );
    assert!(!home.contains("Read <a"), "translated: {home}");

    let post = read(&dir.join("out/fr/blog/first-post/index.html"));
    assert!(
        post.contains(&format!(r#"src="{origin}/wp-content/uploads/photo.jpg""#)),
        "{post}"
    );
    let about = read(&dir.join("out/fr/about/index.html"));
    assert!(
        about.contains(r#"href="https://fr.example.test/blog/first-post/""#),
        "relative link resolved from /about: {about}"
    );
    // The language switch: next to the copy, configured, and on every translated page.
    let switch = read(&dir.join("out/fr/lingojet-switch.js"));
    assert!(
        switch.contains(&format!(r#"origin: "{origin}""#)),
        "{switch}"
    );
    assert!(
        switch.contains(r#"target: "https://{lang}.example.test""#),
        "{switch}"
    );
    assert!(switch.contains(r#"languages: ["en", "fr"]"#), "{switch}");
    assert!(
        switch.contains(r#"style: "both", flags: "en:us", pages: { "/": "/", "/about": "/about""#),
        "{switch}"
    );
    assert!(switch.contains(r#""/old-about": "/about""#), "{switch}");
    assert!(
        home.contains(r#"<script src="https://fr.example.test/lingojet-switch.js" defer"#),
        "{home}"
    );
    // The site's own folder is not written to.
    assert!(!dir.join("source/fr").exists());
}
