//! Read a live website from its address (feature `cli`): whatever made it
//! (WordPress, another CMS, a site built with AI), its pages are fetched one
//! by one, from its home page, its sitemap and the links between them, and
//! saved as files that `site` translates like a built site.
//!
//! - Only the site's own pages (same scheme, host and port; a home page that
//!   redirects to another host, as `http` to `https` or `example.com` to
//!   `www.example.com`, moves the site there), only HTML, never what its
//!   `robots.txt` keeps robots out of, and never more than the page limit.
//! - A page that fails (an error, a timeout, too big) is skipped and said; only
//!   a home page that fails stops the reading, and the pages of the last
//!   reading are then kept.
//! - A page is saved where a static host serves its address: `/` as
//!   `index.html`, `/blog/post/` and `/blog/post` as `blog/post/index.html`,
//!   `/about.html` as `about.html`; one whose file would clash with another's
//!   (`/x.html` and `/x.html/more`, or `/A` and `/a`) is skipped and said.
//! - `pages.json` keeps the address of each file, and the addresses that
//!   redirected to a page.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use tinyjson::JsonValue;

/// What a fetch returned: the final address after redirects, the content
/// type, and the body as text (see [`decode`]).
pub struct Fetched {
    pub url: String,
    pub content_type: String,
    pub body: String,
}

/// Fetches one address: `Ok(None)` for a missing page or a type not worth
/// reading, `Err` for a failure.
pub type Get<'a> = &'a dyn Fn(&str) -> Result<Option<Fetched>, String>;

/// A site read from its address.
pub struct Crawled {
    /// `https://example.com`: scheme and host (and a port that is not the
    /// scheme's), no slash.
    pub origin: String,
    /// The pages, as (file relative to the folder, address path).
    pub pages: BTreeMap<String, String>,
    /// Address paths that redirected to a page read, with that page's path.
    pub aliases: BTreeMap<String, String>,
    /// The origin the site was asked at, when its home page redirected to
    /// another (`http://example.com` for `https://www.example.com`): links
    /// still written with it are links to the site.
    pub former: Option<String>,
}

const MANIFEST: &str = "pages.json";
const SKIPPED_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "svg", "ico", "pdf", "zip", "gz", "mp4", "webm",
    "mp3", "wav", "css", "js", "mjs", "json", "xml", "txt", "woff", "woff2", "ttf", "otf", "eot",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "rss", "atom",
];
/// Sitemaps read at most (an index of indexes could go on).
const MAX_SITEMAPS: usize = 50;

/// `https://example.com` from any address on that site, or `None`: scheme and
/// host in lower case, without the scheme's own port.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = host
        .rsplit_once('@')
        .map_or(host.as_str(), |(_, host)| host);
    let host = match (
        scheme.as_str(),
        host.strip_suffix(":443"),
        host.strip_suffix(":80"),
    ) {
        ("https", Some(bare), _) | ("http", _, Some(bare)) => bare,
        _ => host,
    };
    (!host.is_empty() && !host.starts_with('.')).then(|| format!("{scheme}://{host}"))
}

/// The path of an address on `origin` (`/blog/post`), without query or
/// fragment, or `None` for another site.
fn path_on(origin: &str, url: &str) -> Option<String> {
    if origin_of(url)? != origin {
        return None;
    }
    let after = url.split_once("://")?.1;
    let start = after.find(['/', '?', '#']).unwrap_or(after.len());
    let path = after[start..].split(['?', '#']).next().unwrap_or("");
    Some(if path.starts_with('/') {
        path.to_string()
    } else {
        "/".to_string()
    })
}

/// A page's path as an identity: without its trailing slash (`/a` and `/a/`
/// are one page).
pub fn page_key(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolve a link found on the page at `base` (an absolute address) into an
/// absolute address, or `None` for one that leaves the web (mailto:, tel:,
/// javascript:, a fragment alone).
pub fn absolute(base: &str, link: &str) -> Option<String> {
    let link = link.trim();
    if link.is_empty() || link.starts_with('#') {
        return None;
    }
    if let Some(colon) = link.find(':') {
        if !link[..colon].contains(['/', '?', '#']) {
            let scheme = link[..colon].to_ascii_lowercase();
            return (scheme == "http" || scheme == "https").then(|| link.to_string());
        }
    }
    let origin = origin_of(base)?;
    if let Some(rest) = link.strip_prefix("//") {
        let scheme = &origin[..origin.find(':')?];
        return Some(format!("{scheme}://{rest}"));
    }
    let base_path = path_on(&origin, base)?;
    let (path, tail) = match link.find(['?', '#']) {
        Some(cut) => (&link[..cut], &link[cut..]),
        None => (link, ""),
    };
    let joined = if path.starts_with('/') {
        path.to_string()
    } else if path.is_empty() {
        base_path.clone()
    } else {
        let folder = &base_path[..=base_path.rfind('/').unwrap_or(0)];
        format!("{folder}{path}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let trailing = joined.ends_with('/') || joined.ends_with("/.") || joined.ends_with("/..");
    let mut normal = format!("/{}", parts.join("/"));
    if trailing && normal.len() > 1 {
        normal.push('/');
    }
    Some(format!("{origin}{normal}{tail}"))
}

/// The file a static host serves an address path from, or `None` for a path
/// that cannot be a file here (`..`, a NUL, a backslash, once decoded).
pub fn file_for(path: &str) -> Option<String> {
    let decoded = crate::site::percent_decoded(path);
    let path = decoded.trim_start_matches('/');
    if path.split('/').any(|part| part == ".." || part == ".") || path.contains(['\0', '\\']) {
        return None;
    }
    if path.is_empty() {
        return Some("index.html".to_string());
    }
    if path.ends_with('/') {
        return Some(format!("{path}index.html"));
    }
    let last = path.rsplit('/').next().unwrap_or(path);
    Some(if last.ends_with(".html") || last.ends_with(".htm") {
        path.to_string()
    } else {
        format!("{path}/index.html")
    })
}

fn worth_reading(path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or("");
    match last.rsplit_once('.') {
        Some((_, extension)) => {
            !SKIPPED_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        }
        None => true,
    }
}

/// The `robots.txt` rules every robot follows (`User-agent: *`), read as
/// Google reads them: `*` matches anything, `$` the end, and the longest
/// matching rule wins, `Allow` on a tie.
struct Robots {
    rules: Vec<(bool, String)>,
}

impl Robots {
    fn parse(text: &str) -> Robots {
        let mut rules = Vec::new();
        let mut everyone = false;
        let mut agents_open = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            match key.as_str() {
                "user-agent" => {
                    if !agents_open {
                        everyone = false;
                    }
                    agents_open = true;
                    everyone |= value == "*";
                }
                "allow" | "disallow" => {
                    agents_open = false;
                    if everyone && !value.is_empty() {
                        rules.push((key == "allow", value.to_string()));
                    }
                }
                _ => agents_open = false,
            }
        }
        Robots { rules }
    }

    fn matches(pattern: &str, path: &str) -> bool {
        let (pattern, anchored) = match pattern.strip_suffix('$') {
            Some(bare) => (bare, true),
            None => (pattern, false),
        };
        let pieces: Vec<&str> = pattern.split('*').collect();
        let first = pieces[0];
        if !path.starts_with(first) {
            return false;
        }
        if pieces.len() == 1 {
            return !anchored || path.len() == first.len();
        }
        let mut at = first.len();
        for (index, piece) in pieces.iter().enumerate().skip(1) {
            if index == pieces.len() - 1 && anchored {
                return path.len() >= at + piece.len() && path.ends_with(piece);
            }
            match path[at..].find(piece) {
                Some(found) => at += found + piece.len(),
                None => return false,
            }
        }
        true
    }

    fn allows(&self, path: &str) -> bool {
        let mut best: Option<(usize, bool)> = None;
        for (allow, pattern) in &self.rules {
            if Robots::matches(pattern, path) {
                let length = pattern.len();
                best = match best {
                    Some((l, a)) if l > length || (l == length && a) => Some((l, a)),
                    _ => Some((length, *allow)),
                };
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }
}

/// The addresses a sitemap lists, and whether they are sitemaps themselves
/// (a sitemap index) rather than pages.
fn locations(xml: &str) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find("<loc>") {
        let after = &rest[open + 5..];
        let Some(close) = after.find("</loc>") else {
            break;
        };
        let url = after[..close]
            .trim()
            .trim_start_matches("<![CDATA[")
            .trim_end_matches("]]>")
            .replace("&amp;", "&")
            .trim()
            .to_string();
        out.push(url);
        rest = &after[close + 6..];
    }
    (out, xml.contains("<sitemapindex"))
}

/// The links of a page: `href` of `a` and `area`.
fn links(html: &str) -> Vec<String> {
    let doc = dom_query::Document::from(html);
    doc.select("a[href], area[href]")
        .nodes()
        .iter()
        .filter_map(|node| node.attr("href").map(|href| href.to_string()))
        .collect()
}

/// A fetched body as text: in the charset its content type names, else the
/// one its `<meta>` names, else UTF-8; bytes that do not decode become U+FFFD.
pub fn decode(bytes: &[u8], content_type: &str) -> String {
    let named = |text: &str| -> Option<&'static encoding_rs::Encoding> {
        let lower = text.to_ascii_lowercase();
        let at = lower.find("charset=")? + "charset=".len();
        let label: String = lower[at..]
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
            .collect();
        encoding_rs::Encoding::for_label(label.as_bytes())
    };
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
    let encoding = named(content_type)
        .or_else(|| named(&head))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

/// A page decoded into UTF-8, saying so: a `<meta>` that names another
/// charset would have browsers read the page (and its copies) wrongly.
fn declare_utf8(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let Some(at) = lower.find("charset") else {
        return html.to_string();
    };
    let label: String = lower[at + "charset".len()..]
        .trim_start_matches([' ', '=', '"', '\''])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if label.is_empty() || label == "utf-8" || label == "utf8" {
        return html.to_string();
    }
    let doc = dom_query::Document::from(html);
    doc.select("meta[charset]").set_attr("charset", "utf-8");
    for meta in doc.select("meta[http-equiv]").nodes() {
        let equiv = meta
            .attr("http-equiv")
            .map(|value| value.to_ascii_lowercase());
        if equiv.as_deref() == Some("content-type") {
            meta.set_attr("content", "text/html; charset=utf-8");
        }
    }
    doc.html().to_string()
}

/// Whether `file` can sit next to the files already taken: neither a file
/// where a folder of it is, nor a folder where it is a file, whatever the case.
fn fits(file: &str, files: &HashSet<String>, folders: &HashSet<String>) -> bool {
    let lower = file.to_lowercase();
    if files.contains(&lower) || folders.contains(&lower) {
        return false;
    }
    let parts: Vec<&str> = lower.split('/').collect();
    (1..parts.len()).all(|end| !files.contains(&parts[..end].join("/")))
}

fn take(file: &str, files: &mut HashSet<String>, folders: &mut HashSet<String>) {
    let lower = file.to_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    for end in 1..parts.len() {
        folders.insert(parts[..end].join("/"));
    }
    files.insert(lower);
}

/// Read the site at `start`, at most `max_pages` pages, into `dir`. `get`
/// fetches an address. The pages of an earlier reading in `dir` are replaced
/// only once this one has read at least the home page.
pub fn crawl(
    start: &str,
    max_pages: usize,
    dir: &Path,
    get: Get,
    progress: &dyn Fn(&str),
) -> Result<Crawled, String> {
    let mut origin = origin_of(start).ok_or_else(|| format!("not a web address: {start:?}"))?;
    let start_path = path_on(&origin, start).unwrap_or_else(|| "/".to_string());
    // The home page first: it may move the site (http to https, the bare domain to www).
    let home = get(&format!("{origin}{start_path}"))?
        .ok_or_else(|| format!("{start}: no HTML page there"))?;
    let mut former = None;
    if let Some(moved) = origin_of(&home.url).filter(|moved| *moved != origin) {
        progress(&format!("{origin} redirects to {moved}: reading {moved}"));
        former = Some(std::mem::replace(&mut origin, moved));
    }
    // The path of an address on the site, written with its origin or its former one.
    let on_site = |url: &str| {
        path_on(&origin, url).or_else(|| former.as_deref().and_then(|former| path_on(former, url)))
    };
    let robots = match get(&format!("{origin}/robots.txt")) {
        Ok(Some(text)) => Robots::parse(&text.body),
        Ok(None) => Robots { rules: Vec::new() },
        // As Google does: a robots.txt that fails keeps robots out, until it answers.
        Err(error) => {
            progress(&format!(
                "{origin}/robots.txt failed ({error}): only the home page is read"
            ));
            Robots {
                rules: vec![(false, "/".to_string())],
            }
        }
    };

    let partial: PathBuf = dir.with_extension("partial");
    if partial.exists() {
        std::fs::remove_dir_all(&partial)
            .map_err(|error| format!("{}: {error}", partial.display()))?;
    }
    std::fs::create_dir_all(&partial).map_err(|error| format!("{}: {error}", partial.display()))?;

    let mut queue: VecDeque<String> = VecDeque::new();
    let mut seen: HashSet<String> = HashSet::new();
    // The home page is read whatever robots.txt says: its address was given.
    let home_path = path_on(&origin, &home.url).unwrap_or_else(|| "/".to_string());
    seen.insert(page_key(&start_path));
    seen.insert(page_key(&home_path));
    queue.push_back(start_path.clone());
    let mut enqueue = |url: &str, queue: &mut VecDeque<String>| {
        if let Some(path) = on_site(url) {
            if worth_reading(&path) && robots.allows(&path) && seen.insert(page_key(&path)) {
                queue.push_back(path);
            }
        }
    };
    let mut maps = vec![format!("{origin}/sitemap.xml")];
    let mut read_maps = 0;
    while let Some(map) = maps.pop() {
        if read_maps >= MAX_SITEMAPS {
            break;
        }
        read_maps += 1;
        let xml = match get(&map) {
            Ok(Some(xml)) => xml,
            Ok(None) => continue,
            Err(error) => {
                progress(&format!("skipped the sitemap {map}: {error}"));
                continue;
            }
        };
        let (listed, index) = locations(&xml.body);
        for url in listed {
            if index {
                if let Some(path) = on_site(&url) {
                    maps.push(format!("{origin}{path}"));
                }
            } else {
                enqueue(&url, &mut queue);
            }
        }
    }

    let mut pages: BTreeMap<String, String> = BTreeMap::new();
    let mut by_key: HashMap<String, String> = HashMap::new();
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    let mut files: HashSet<String> = HashSet::new();
    let mut folders: HashSet<String> = HashSet::new();
    let mut first = Some(home);
    while let Some(path) = queue.pop_front() {
        // The home page, fetched already, is always first in the queue.
        if pages.len() >= max_pages {
            progress(&format!("stopped at {max_pages} pages (--max-pages)"));
            break;
        }
        let url = format!("{origin}{path}");
        let page = match first.take() {
            Some(home) => home,
            None => match get(&url) {
                Ok(Some(page)) => page,
                Ok(None) => continue,
                Err(error) => {
                    progress(&format!("skipped {url}: {error}"));
                    continue;
                }
            },
        };
        if !page.content_type.to_ascii_lowercase().contains("html") {
            continue;
        }
        let Some(final_path) = path_on(&origin, &page.url) else {
            continue;
        };
        // An address that redirected to a page read is that page.
        if let Some(known) = by_key.get(&page_key(&final_path)) {
            if page_key(known) != page_key(&path) {
                aliases.insert(path.clone(), known.clone());
            }
            continue;
        }
        let Some(file) = file_for(&final_path) else {
            progress(&format!("skipped {url}: not a path a file can have"));
            continue;
        };
        // `/a/index.html` is `/a/`, a page read already.
        if let Some(known) = pages.get(&file) {
            aliases.insert(path.clone(), known.clone());
            continue;
        }
        if !fits(&file, &files, &folders) {
            progress(&format!(
                "skipped {url}: its file {file} clashes with another page's"
            ));
            continue;
        }
        let target = partial.join(&file);
        let written = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, declare_utf8(&page.body)));
        if let Err(error) = written {
            progress(&format!("skipped {url}: {file}: {error}"));
            continue;
        }
        take(&file, &mut files, &mut folders);
        for link in links(&page.body) {
            if let Some(next) = absolute(&page.url, &link) {
                enqueue(&next, &mut queue);
            }
        }
        by_key.insert(page_key(&final_path), final_path.clone());
        if page_key(&final_path) != page_key(&path) {
            aliases.insert(path.clone(), final_path.clone());
        }
        pages.insert(file, final_path);
        if pages.len().is_multiple_of(25) {
            progress(&format!("{} pages read", pages.len()));
        }
    }
    if pages.is_empty() {
        std::fs::remove_dir_all(&partial)
            .map_err(|error| format!("{}: {error}", partial.display()))?;
        return Err(format!("no HTML page could be read at {start}"));
    }
    progress(&format!("{} pages read from {origin}", pages.len()));
    let crawled = Crawled {
        origin,
        pages,
        aliases,
        former,
    };
    write_manifest(&partial, &crawled)?;
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    std::fs::rename(&partial, dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    Ok(crawled)
}

fn write_manifest(dir: &Path, crawled: &Crawled) -> Result<(), String> {
    let object = |map: &BTreeMap<String, String>| {
        JsonValue::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), JsonValue::String(value.clone())))
                .collect(),
        )
    };
    let manifest: HashMap<String, JsonValue> = [
        (
            "origin".to_string(),
            JsonValue::String(crawled.origin.clone()),
        ),
        ("pages".to_string(), object(&crawled.pages)),
        ("aliases".to_string(), object(&crawled.aliases)),
    ]
    .into_iter()
    .chain(
        crawled
            .former
            .iter()
            .map(|former| ("former".to_string(), JsonValue::String(former.clone()))),
    )
    .into_iter()
    .collect();
    let json = JsonValue::Object(manifest)
        .stringify()
        .map_err(|error| format!("{MANIFEST}: {error}"))?;
    std::fs::write(dir.join(MANIFEST), json).map_err(|error| format!("{MANIFEST}: {error}"))
}

/// A site read earlier into `dir`, from its `pages.json`.
pub fn read_crawled(dir: &Path) -> Result<Crawled, String> {
    let path: PathBuf = dir.join(MANIFEST);
    let text =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: JsonValue = text
        .parse()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let JsonValue::Object(fields) = value else {
        return Err(format!("{}: expected an object", path.display()));
    };
    let Some(JsonValue::String(origin)) = fields.get("origin") else {
        return Err(format!("{}: no origin", path.display()));
    };
    let strings = |key: &str| -> BTreeMap<String, String> {
        match fields.get(key) {
            Some(JsonValue::Object(list)) => list
                .iter()
                .filter_map(|(file, path)| match path {
                    JsonValue::String(path) => Some((file.clone(), path.clone())),
                    _ => None,
                })
                .collect(),
            _ => BTreeMap::new(),
        }
    };
    Ok(Crawled {
        origin: origin.clone(),
        pages: strings("pages"),
        aliases: strings("aliases"),
        former: match fields.get("former") {
            Some(JsonValue::String(former)) => Some(former.clone()),
            _ => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_resolve_against_their_page() {
        let base = "https://example.com/blog/post";
        assert_eq!(
            absolute(base, "other").as_deref(),
            Some("https://example.com/blog/other")
        );
        assert_eq!(
            absolute(base, "../about/").as_deref(),
            Some("https://example.com/about/")
        );
        assert_eq!(
            absolute(base, "/contact?x=1#top").as_deref(),
            Some("https://example.com/contact?x=1#top")
        );
        assert_eq!(
            absolute(base, "//cdn.example.org/a.js").as_deref(),
            Some("https://cdn.example.org/a.js")
        );
        assert_eq!(absolute(base, "mailto:hi@example.com"), None);
        assert_eq!(absolute(base, "#top"), None);
        assert_eq!(
            path_on("https://example.com", "https://example.com"),
            Some("/".to_string())
        );
        assert_eq!(
            path_on("https://example.com", "HTTPS://Example.COM:443/x"),
            Some("/x".to_string())
        );
        assert_eq!(path_on("https://example.com", "https://other.com/x"), None);
        assert_eq!(
            origin_of("http://Example.com:80/a").as_deref(),
            Some("http://example.com")
        );
        assert_eq!(
            origin_of("https://example.com:8443/").as_deref(),
            Some("https://example.com:8443")
        );
        assert_eq!(origin_of("https://../x"), None);
    }

    #[test]
    fn pages_go_where_a_static_host_serves_them_and_never_outside() {
        assert_eq!(file_for("/").as_deref(), Some("index.html"));
        assert_eq!(
            file_for("/blog/post/").as_deref(),
            Some("blog/post/index.html")
        );
        assert_eq!(
            file_for("/blog/post").as_deref(),
            Some("blog/post/index.html")
        );
        assert_eq!(file_for("/about.html").as_deref(), Some("about.html"));
        assert_eq!(file_for("/caf%C3%A9").as_deref(), Some("café/index.html"));
        assert_eq!(file_for("/a/%2e%2e/%2e%2e/etc"), None);
        assert_eq!(file_for("/a/../b"), None);
        assert!(worth_reading("/blog/post"));
        assert!(!worth_reading("/wp-content/logo.PNG"));
        let (mut files, mut folders) = (HashSet::new(), HashSet::new());
        take("x.html", &mut files, &mut folders);
        assert!(!fits("x.html/sub/index.html", &files, &folders));
        take("a/index.html", &mut files, &mut folders);
        assert!(!fits("A/index.html", &files, &folders));
        assert!(!fits("a", &files, &folders));
        assert!(fits("b/index.html", &files, &folders));
    }

    #[test]
    fn robots_are_read_as_google_reads_them() {
        let robots = Robots::parse(
            "User-agent: Googlebot\nDisallow: /nogoogle\n\nUser-agent: *\nDisallow: /wp-admin/\nAllow: /wp-admin/admin-ajax.php\nDisallow: /*/private/\nDisallow: /*.pdf$\nDisallow:\n",
        );
        assert!(robots.allows("/nogoogle"));
        assert!(!robots.allows("/wp-admin/options.php"));
        assert!(robots.allows("/wp-admin/admin-ajax.php"));
        assert!(!robots.allows("/shop/private/page"));
        assert!(!robots.allows("/files/guide.pdf"));
        assert!(robots.allows("/files/guide.pdf.html"));
        assert!(robots.allows("/"));
        let (urls, index) = locations("<urlset><url><loc>https://example.com/a</loc></url><url><loc> https://example.com/b?x=1&amp;y=2 </loc></url></urlset>");
        assert_eq!(
            urls,
            vec!["https://example.com/a", "https://example.com/b?x=1&y=2"]
        );
        assert!(!index);
        let (maps, index) = locations("<sitemapindex><sitemap><loc>https://example.com/sitemap-pages.xml</loc></sitemap></sitemapindex>");
        assert_eq!(maps.len(), 1);
        assert!(index);
    }

    #[test]
    fn bodies_decode_in_their_charset() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=iso-8859-1"), "café");
        assert_eq!(
            decode(b"<meta charset=\"windows-1252\"><p>\x93ok\x94", "text/html"),
            "<meta charset=\"windows-1252\"><p>\u{201c}ok\u{201d}"
        );
        assert_eq!(decode("café".as_bytes(), "text/html"), "café");
        let page = declare_utf8(
            r#"<html><head><meta charset="ISO-8859-1"><meta http-equiv="Content-Type" content="text/html; charset=iso-8859-1"></head><body>café</body></html>"#,
        );
        assert!(page.contains(r#"<meta charset="utf-8">"#), "{page}");
        assert!(
            page.contains(r#"content="text/html; charset=utf-8""#),
            "{page}"
        );
        assert!(!page.to_ascii_lowercase().contains("8859"), "{page}");
        let plain = r#"<meta charset="utf-8"><p>ok</p>"#;
        assert_eq!(declare_utf8(plain), plain);
    }
}
