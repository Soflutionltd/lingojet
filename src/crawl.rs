//! Read a live website from its address (feature `cli`): whatever made it
//! (WordPress, another CMS, a site built with AI), its pages are fetched one
//! by one, from its home page, its sitemap and the links between them, and
//! saved as files that `site` translates like a built site.
//!
//! Only the site's own pages are read (same scheme and host), only HTML,
//! never what its `robots.txt` asks robots not to read, and never more than
//! the page limit. A page is saved where a static host serves its address:
//! `/` as `index.html`, `/blog/post/` and `/blog/post` as
//! `blog/post/index.html`, `/about.html` as `about.html`; `pages.json`
//! keeps the address of each file.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use tinyjson::JsonValue;

/// What a fetch returned: the final address after redirects, the content
/// type, and the body.
pub struct Fetched {
    pub url: String,
    pub content_type: String,
    pub body: String,
}

/// Fetches one address (`None`: not found, or not worth reading).
pub type Get<'a> = &'a dyn Fn(&str) -> Result<Option<Fetched>, String>;

/// A site read from its address.
pub struct Crawled {
    /// `https://example.com`: scheme and host, no slash.
    pub origin: String,
    /// The pages, as (file relative to the folder, address path).
    pub pages: BTreeMap<String, String>,
}

const MANIFEST: &str = "pages.json";
const SKIPPED_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "svg", "ico", "pdf", "zip", "gz", "mp4", "webm",
    "mp3", "wav", "css", "js", "mjs", "json", "xml", "txt", "woff", "woff2", "ttf", "otf", "eot",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "rss", "atom",
];

/// `https://example.com` from any address on that site, or `None`.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{}", host.to_ascii_lowercase()))
}

/// The path of an address on `origin` (`/blog/post`), without query or
/// fragment, or `None` for another site.
fn path_on(origin: &str, url: &str) -> Option<String> {
    if origin_of(url)? != origin {
        return None;
    }
    let after = &url[origin.len()..];
    let path = after.split(['?', '#']).next().unwrap_or("");
    Some(if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    })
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

/// The file a static host serves an address path from.
pub fn file_for(path: &str) -> String {
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        return "index.html".to_string();
    }
    if path.ends_with('/') {
        return format!("{path}index.html");
    }
    let last = path.rsplit('/').next().unwrap_or(path);
    if last.ends_with(".html") || last.ends_with(".htm") {
        path.to_string()
    } else {
        format!("{path}/index.html")
    }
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

/// The paths `robots.txt` keeps every robot out of (`User-agent: *`).
fn disallowed(robots: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut everyone = false;
    let mut in_group = false;
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "user-agent" => {
                if !in_group {
                    everyone = false;
                }
                in_group = true;
                everyone |= value == "*";
            }
            "disallow" => {
                in_group = false;
                if everyone && !value.is_empty() {
                    out.push(value.to_string());
                }
            }
            _ => in_group = false,
        }
    }
    out
}

/// The addresses a sitemap (or sitemap index) lists, in `<loc>` elements.
fn locations(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find("<loc>") {
        let after = &rest[open + 5..];
        let Some(close) = after.find("</loc>") else {
            break;
        };
        let url = after[..close]
            .trim()
            .replace("&amp;", "&")
            .trim_start_matches("<![CDATA[")
            .trim_end_matches("]]>")
            .to_string();
        out.push(url);
        rest = &after[close + 6..];
    }
    out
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

/// Read the site at `start`, at most `max_pages` pages, into `dir` (emptied
/// first). `get` fetches an address.
pub fn crawl(
    start: &str,
    max_pages: usize,
    dir: &Path,
    get: Get,
    progress: &dyn Fn(&str),
) -> Result<Crawled, String> {
    let origin = origin_of(start).ok_or_else(|| format!("not a web address: {start:?}"))?;
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let blocked = match get(&format!("{origin}/robots.txt"))? {
        Some(robots) => disallowed(&robots.body),
        None => Vec::new(),
    };
    let allowed = |path: &str| {
        !blocked
            .iter()
            .any(|prefix| path.starts_with(prefix.as_str()))
    };

    let mut queue: VecDeque<String> = VecDeque::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut enqueue = |url: &str, queue: &mut VecDeque<String>| {
        if let Some(path) = path_on(&origin, url) {
            if worth_reading(&path) && allowed(&path) && seen.insert(path.clone()) {
                queue.push_back(path);
            }
        }
    };
    let start_path = path_on(&origin, start).unwrap_or_else(|| "/".to_string());
    enqueue(&format!("{origin}{start_path}"), &mut queue);
    // The sitemap, and the sitemaps a sitemap index lists.
    let mut maps = vec![format!("{origin}/sitemap.xml")];
    let mut read_maps = 0;
    while let Some(map) = maps.pop() {
        if read_maps >= 50 {
            break;
        }
        read_maps += 1;
        let Some(xml) = get(&map)? else {
            continue;
        };
        for url in locations(&xml.body) {
            if url.ends_with(".xml") || url.contains("sitemap") {
                if path_on(&origin, &url).is_some() {
                    maps.push(url);
                }
            } else {
                enqueue(&url, &mut queue);
            }
        }
    }

    let mut pages: BTreeMap<String, String> = BTreeMap::new();
    let mut files: HashSet<String> = HashSet::new();
    while let Some(path) = queue.pop_front() {
        if pages.len() >= max_pages {
            progress(&format!("stopped at {max_pages} pages (--max-pages)"));
            break;
        }
        let url = format!("{origin}{path}");
        let Some(page) = get(&url)? else {
            continue;
        };
        if !page.content_type.to_ascii_lowercase().contains("text/html") {
            continue;
        }
        // A redirect to another page of the site is read there.
        let Some(final_path) = path_on(&origin, &page.url) else {
            continue;
        };
        let file = file_for(&final_path);
        if !files.insert(file.clone()) {
            continue;
        }
        for link in links(&page.body) {
            if let Some(next) = absolute(&page.url, &link) {
                enqueue(&next, &mut queue);
            }
        }
        let target = dir.join(&file);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        std::fs::write(&target, &page.body)
            .map_err(|error| format!("{}: {error}", target.display()))?;
        pages.insert(file, final_path);
        if pages.len().is_multiple_of(25) {
            progress(&format!("{} pages read", pages.len()));
        }
    }
    if pages.is_empty() {
        return Err(format!("no HTML page could be read at {start}"));
    }
    progress(&format!("{} pages read from {origin}", pages.len()));
    let manifest: std::collections::HashMap<String, JsonValue> = [
        ("origin".to_string(), JsonValue::String(origin.clone())),
        (
            "pages".to_string(),
            JsonValue::Object(
                pages
                    .iter()
                    .map(|(file, path)| (file.clone(), JsonValue::String(path.clone())))
                    .collect(),
            ),
        ),
    ]
    .into_iter()
    .collect();
    let json = JsonValue::Object(manifest)
        .stringify()
        .map_err(|error| format!("{MANIFEST}: {error}"))?;
    std::fs::write(dir.join(MANIFEST), json).map_err(|error| format!("{MANIFEST}: {error}"))?;
    Ok(Crawled { origin, pages })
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
    let Some(JsonValue::Object(list)) = fields.get("pages") else {
        return Err(format!("{}: no pages", path.display()));
    };
    let pages = list
        .iter()
        .filter_map(|(file, path)| match path {
            JsonValue::String(path) => Some((file.clone(), path.clone())),
            _ => None,
        })
        .collect();
    Ok(Crawled {
        origin: origin.clone(),
        pages,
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
            absolute(base, "HTTPS://Example.com/x").as_deref(),
            Some("HTTPS://Example.com/x")
        );
        assert_eq!(
            path_on("https://example.com", "https://example.com"),
            Some("/".to_string())
        );
        assert_eq!(path_on("https://example.com", "https://other.com/x"), None);
    }

    #[test]
    fn pages_go_where_a_static_host_serves_them() {
        assert_eq!(file_for("/"), "index.html");
        assert_eq!(file_for("/blog/post/"), "blog/post/index.html");
        assert_eq!(file_for("/blog/post"), "blog/post/index.html");
        assert_eq!(file_for("/about.html"), "about.html");
        assert!(worth_reading("/blog/post"));
        assert!(!worth_reading("/wp-content/logo.PNG"));
    }

    #[test]
    fn robots_and_sitemaps_are_read() {
        let robots = "User-agent: Googlebot\nDisallow: /nogoogle\n\nUser-agent: *\nDisallow: /wp-admin/\nDisallow:\n";
        assert_eq!(disallowed(robots), vec!["/wp-admin/".to_string()]);
        let xml = "<urlset><url><loc>https://example.com/a</loc></url><url><loc> https://example.com/b?x=1&amp;y=2 </loc></url></urlset>";
        assert_eq!(
            locations(xml),
            vec!["https://example.com/a", "https://example.com/b?x=1&y=2"]
        );
    }
}
