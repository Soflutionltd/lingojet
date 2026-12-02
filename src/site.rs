//! Translate a built website (feature `cli`): every HTML page of a folder,
//! into one sub-folder per language (`dist/en/`, `dist/de/`...), with a
//! translation memory so that a sentence is translated once.
//!
//! - Links between pages lead to the same language (`/about` becomes
//!   `/en/about` on an English page); files that are not pages (images,
//!   scripts, PDFs) are reached where they are.
//! - With a site URL, every page lists its other languages
//!   (`<link rel="alternate" hreflang>`), the originals included.
//! - The memory (`memory.json` in the memory folder) maps each fragment of the
//!   site to its translation, per language: a later run translates only what is
//!   new, and drops what the site no longer has. `corrections.json`, next to
//!   it, holds translations written by hand: they win over the model, and are
//!   never overwritten.
//! - A SvelteKit page gets `data-sveltekit-reload` on its body: a link then
//!   loads the translated page, instead of the client router rendering the
//!   original one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use tinyjson::JsonValue;

use crate::engine::Translation;
use crate::html::{translate_fragments, Page};

/// What to translate, and how.
pub struct SiteOptions {
    /// The built site.
    pub dir: PathBuf,
    /// The language it is written in.
    pub from: String,
    /// The languages to translate it into.
    pub to: Vec<String>,
    /// The address of the site (`https://example.com`), for the alternate
    /// language links; without it, none are written.
    pub site_url: Option<String>,
    /// The path the site is served under (`/` at the root, `/docs` under it).
    pub base: String,
    /// The folder of the translation memory and the corrections.
    pub memory_dir: PathBuf,
    /// A site read from its address (`crate::crawl`), translated into
    /// standalone copies instead of folders next to its pages.
    pub remote: Option<Remote>,
    /// Add the language switch (`lingojet-switch.js`) to the translated
    /// pages, and to the originals of a built site with a site URL.
    pub switch: bool,
    /// How the switch shows the languages: `names`, `flags` or `both`.
    pub switch_style: String,
    /// The country of a language's flag, where the default does not suit:
    /// `en:us,pt:br`.
    pub switch_flags: String,
}

/// The file of the language switch, next to the translated pages.
pub const SWITCH_FILE: &str = "lingojet-switch.js";

/// The language switch script, its configuration filled in.
fn switch_script(
    options: &SiteOptions,
    languages: &[String],
    origin: &str,
    target: &str,
    pages: Option<&HashMap<String, String>>,
) -> String {
    let source = include_str!("switch.js");
    let quoted: Vec<String> = languages.iter().map(|lang| json_string(lang)).collect();
    // The pages that have copies, by key, with the path their copies have:
    // `null` for a built site, where every page has its copies.
    let pages = match pages {
        Some(pages) => format!(
            "{{ {} }}",
            pages
                .iter()
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .map(|(key, path)| format!("{}: {}", json_string(key), json_string(path)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => "null".to_string(),
    };
    let config = format!(
        "{{ from: {}, languages: [{}], origin: {}, target: {}, style: {}, flags: {}, pages: {pages} }}",
        json_string(&options.from),
        quoted.join(", "),
        json_string(origin),
        json_string(target),
        json_string(&options.switch_style),
        json_string(&options.switch_flags)
    );
    let start = source
        .find("/*LINGOJET_CONFIG*/")
        .map(|at| at + "/*LINGOJET_CONFIG*/".len());
    let end = source.find("/*END*/");
    match (start, end) {
        (Some(start), Some(end)) => format!("{} {config} {}", &source[..start], &source[end..]),
        _ => source.to_string(),
    }
}

/// A live site read from its address: where its pages came from, and where
/// their translations go.
pub struct Remote {
    /// `https://example.com`.
    pub origin: String,
    /// The address of a translated copy, `{lang}` standing for its language:
    /// `https://{lang}.example.com` or `https://example.com/{lang}`.
    pub target: String,
    /// Each page read, as (file in `dir`, address path).
    pub pages: BTreeMap<String, String>,
    /// Address paths that redirected to a page read, with that page's path:
    /// links to them lead to that page's copy.
    pub aliases: BTreeMap<String, String>,
    /// The origin the site was asked at, when its home page redirected to
    /// another: links written with it are links to the site.
    pub former: Option<String>,
    /// Where the copies are written: `<out>/<lang>/`, each ready to be served
    /// at its target address.
    pub out: PathBuf,
}

impl Remote {
    fn target_for(&self, lang: &str) -> String {
        self.target
            .replace("{lang}", lang)
            .trim_end_matches('/')
            .to_string()
    }

    /// A page's path as a key: decoded, without its trailing slash.
    fn key(path: &str) -> String {
        let decoded = percent_decoded(path);
        let trimmed = decoded.trim_end_matches('/');
        if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Rewrite one URL of the page in the file `page` for its copy in `lang`:
    /// a link to a page read leads to that page's copy, anything else of the
    /// site (images, styles, scripts, pages not read) to the original site.
    fn rewrite(
        &self,
        url: &str,
        link: bool,
        page: &str,
        lang: &str,
        read: &HashMap<String, String>,
    ) -> Option<String> {
        let base = format!("{}{}", self.origin, self.pages.get(page)?);
        let mut absolute = crate::crawl::absolute(&base, url)?;
        if let Some(former) = &self.former {
            let on_former = absolute
                .strip_prefix(former.as_str())
                .filter(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']));
            if let Some(rest) = on_former {
                absolute = format!("{}{rest}", self.origin);
            }
        }
        let rest = absolute.strip_prefix(&self.origin)?;
        if !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        let cut = rest.find(['?', '#']).unwrap_or(rest.len());
        let (path, tail) = rest.split_at(cut);
        if link {
            if let Some(found) = read.get(&Remote::key(path)) {
                return Some(format!("{}{found}{tail}", self.target_for(lang)));
            }
        }
        Some(absolute)
    }
}

/// What a language took.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LanguageReport {
    pub lang: String,
    pub pages: usize,
    /// Distinct fragments of the site.
    pub fragments: usize,
    /// Translated by the model in this run.
    pub translated: usize,
    /// Taken from the memory.
    pub remembered: usize,
    /// Taken from the corrections.
    pub corrected: usize,
    pub seconds: f64,
}

/// A memory: per language, fragment to translation.
type Memory = BTreeMap<String, BTreeMap<String, String>>;

const MEMORY_FILE: &str = "memory.json";
const CORRECTIONS_FILE: &str = "corrections.json";

fn valid_lang(lang: &str) -> bool {
    !lang.is_empty()
        && lang.len() <= 16
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The HTML pages under `dir`, relative, with `/` separators, sorted; the
/// language folders `skip` holds at the top are left out, and so are hidden
/// folders and `node_modules`.
fn pages(dir: &Path, skip: &[String]) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut folders = vec![(dir.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        let entries =
            std::fs::read_dir(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("{}: {error}", folder.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", entry.path().display()))?;
            let relative = format!("{prefix}{name}");
            if kind.is_dir() {
                let top_language = prefix.is_empty() && skip.contains(&name);
                if !top_language && !name.starts_with('.') && name != "node_modules" {
                    folders.push((entry.path(), format!("{relative}/")));
                }
            } else if kind.is_file() && (name.ends_with(".html") || name.ends_with(".htm")) {
                found.push(relative);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn read_json(path: &Path) -> Result<Option<JsonValue>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .parse::<JsonValue>()
            .map(Some)
            .map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// `{"en": {"fragment": "translation"}}` from a JSON object.
fn languages_of(value: &JsonValue, path: &Path) -> Result<Memory, String> {
    let JsonValue::Object(languages) = value else {
        return Err(format!(
            "{}: expected an object of languages",
            path.display()
        ));
    };
    let mut memory = Memory::new();
    for (lang, entries) in languages {
        let JsonValue::Object(entries) = entries else {
            return Err(format!("{}: \"{lang}\" is not an object", path.display()));
        };
        let mut map = BTreeMap::new();
        for (source, target) in entries {
            let JsonValue::String(target) = target else {
                return Err(format!(
                    "{}: a translation in \"{lang}\" is not a string",
                    path.display()
                ));
            };
            map.insert(source.clone(), target.clone());
        }
        memory.insert(lang.clone(), map);
    }
    Ok(memory)
}

/// The memory, if it was made from `from`.
fn read_memory(dir: &Path, from: &str) -> Result<Memory, String> {
    let path = dir.join(MEMORY_FILE);
    let Some(value) = read_json(&path)? else {
        return Ok(Memory::new());
    };
    let JsonValue::Object(fields) = &value else {
        return Err(format!("{}: expected an object", path.display()));
    };
    if !matches!(fields.get("from"), Some(JsonValue::String(source)) if source == from) {
        return Ok(Memory::new());
    }
    match fields.get("translations") {
        Some(translations) => languages_of(translations, &path),
        None => Ok(Memory::new()),
    }
}

fn read_corrections(dir: &Path) -> Result<Memory, String> {
    let path = dir.join(CORRECTIONS_FILE);
    match read_json(&path)? {
        Some(value) => languages_of(&value, &path),
        None => Ok(Memory::new()),
    }
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The memory as JSON, sorted and one entry per line, for readable diffs.
fn memory_json(from: &str, memory: &Memory) -> String {
    let mut out = format!(
        "{{\n  \"from\": {},\n  \"translations\": {{",
        json_string(from)
    );
    for (index, (lang, entries)) in memory.iter().enumerate() {
        out.push_str(if index == 0 { "\n" } else { ",\n" });
        out.push_str(&format!("    {}: {{", json_string(lang)));
        for (entry, (source, target)) in entries.iter().enumerate() {
            out.push_str(if entry == 0 { "\n" } else { ",\n" });
            out.push_str(&format!(
                "      {}: {}",
                json_string(source),
                json_string(target)
            ));
        }
        out.push_str(if entries.is_empty() { "}" } else { "\n    }" });
    }
    out.push_str(if memory.is_empty() {
        "}\n}\n"
    } else {
        "\n  }\n}\n"
    });
    out
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

/// `base` as `/` or `/path/` (leading and trailing slash).
fn base_path(base: &str) -> String {
    let trimmed = base.trim_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{trimmed}/")
    }
}

/// The page a site path (relative to the site root, no leading slash, no
/// query) is, if any: the file itself, `x.html` for `x`, `x/index.html`.
fn page_at(path: &str, pages: &HashSet<String>) -> Option<String> {
    let path = percent_decoded(path.trim_start_matches('/'));
    let path = path.as_str();
    let candidates = if path.is_empty() || path.ends_with('/') {
        vec![format!("{path}index.html")]
    } else {
        vec![
            path.to_string(),
            format!("{path}.html"),
            format!("{path}/index.html"),
        ]
    };
    candidates
        .into_iter()
        .find(|candidate| pages.contains(candidate))
}

/// `text` with its `%XX` escapes decoded (`my%20page` is `my page`); an
/// escape that is not UTF-8 is kept as written.
pub(crate) fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// `relative` resolved against the folder `folder` ("" or "blog/"), with `.`
/// and `..` applied; `None` when it climbs above the site root.
fn resolve(folder: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    let trailing = relative.ends_with('/') || relative.ends_with("/.") || relative.ends_with("/..");
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    let mut path = parts.join("/");
    if trailing && !path.is_empty() {
        path.push('/');
    }
    Some(path)
}

/// Whether `url` leaves the site's paths alone: a fragment, a scheme
/// (`https:`, `mailto:`, `data:`), or protocol-relative.
fn external(url: &str) -> bool {
    if url.is_empty() || url.starts_with('#') || url.starts_with("//") {
        return true;
    }
    match url.find(':') {
        Some(colon) => !url[..colon].contains(['/', '?', '#']),
        None => false,
    }
}

/// Rewrite one URL of the page `page` ("blog/a.html") for its copy in `lang`.
fn rewrite_url(
    url: &str,
    link: bool,
    page: &str,
    lang: &str,
    base: &str,
    pages: &HashSet<String>,
) -> Option<String> {
    if external(url) {
        return None;
    }
    let cut = url.find(['?', '#']).unwrap_or(url.len());
    let (path, rest) = url.split_at(cut);
    let folder = page.rfind('/').map_or("", |slash| &page[..=slash]);
    if let Some(absolute) = path.strip_prefix('/') {
        // From the site root: only links to pages change.
        let inside = format!("/{absolute}");
        let local = if base == "/" {
            inside
        } else if inside == base.trim_end_matches('/') {
            "/".to_string()
        } else {
            format!("/{}", inside.strip_prefix(base)?)
        };
        if link && page_at(&local, pages).is_some() {
            return Some(format!(
                "{base}{lang}/{}{rest}",
                local.trim_start_matches('/')
            ));
        }
        return None;
    }
    let target = resolve(folder, path)?;
    if link && (path.is_empty() || page_at(&target, pages).is_some()) {
        // Another page: its copy in `lang` sits at the same relative place.
        return None;
    }
    // A file: one folder further up than before.
    let depth = folder.matches('/').count();
    Some(format!("{}{target}{rest}", "../".repeat(depth + 1)))
}

/// A `srcset` with each image URL changed by `rewrite`: candidates are a URL
/// (which may hold commas, as a `data:` URL does) then descriptors (`2x`,
/// `480w`), separated by commas.
fn rewrite_srcset(value: &str, rewrite: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = Vec::new();
    let mut rest = value;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let url_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let mut url = &rest[..url_end];
        rest = &rest[url_end..];
        let mut descriptors = "";
        if let Some(stripped) = url.strip_suffix(',') {
            url = stripped;
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            descriptors = rest[..end].trim();
            rest = &rest[end..];
        }
        let url = rewrite(url).unwrap_or_else(|| url.to_string());
        out.push(if descriptors.is_empty() {
            url
        } else {
            format!("{url} {descriptors}")
        });
    }
    out.join(", ")
}

/// CSS with each relative `url(...)` changed by `rewrite`; `None` when none
/// changes.
fn rewrite_css_urls(css: &str, rewrite: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(css.len());
    let mut changed = false;
    let mut rest = css;
    while let Some(open) = rest.find("url(") {
        out.push_str(&rest[..open + 4]);
        let after = &rest[open + 4..];
        let Some(close) = after.find(')') else {
            rest = after;
            break;
        };
        let inner = after[..close].trim();
        let quote = inner
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
            .map(String::from)
            .unwrap_or_default();
        let url = inner.trim_matches(|c| c == '"' || c == '\'');
        match rewrite(url) {
            Some(new) => {
                out.push_str(&format!("{quote}{new}{quote}"));
                changed = true;
            }
            None => out.push_str(&after[..close]),
        }
        out.push(')');
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// `code` with each string literal that is a relative path (`"./x"`,
/// `'../x'`) changed by `rewrite`; `None` when none changes.
fn rewrite_relative_strings(
    code: &str,
    rewrite: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut out = String::with_capacity(code.len());
    let mut changed = false;
    let mut rest = code;
    while let Some(open) = rest.find(['"', '\'']) {
        let quote = &rest[open..=open];
        let after = &rest[open + 1..];
        out.push_str(&rest[..=open]);
        let Some(close) = after.find(quote) else {
            rest = after;
            break;
        };
        let literal = &after[..close];
        let relative = literal.starts_with("./") || literal.starts_with("../");
        match rewrite(literal).filter(|_| relative && !literal.contains('\\')) {
            Some(new) => {
                out.push_str(&new);
                changed = true;
            }
            None => out.push_str(literal),
        }
        out.push_str(quote);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// The address of `page` in `lang` (`None`: the original).
fn page_url(site: &str, base: &str, lang: Option<&str>, page: &str) -> String {
    let path = if page == "index.html" {
        ""
    } else {
        page.strip_suffix("/index.html")
            .map_or(page, |folder| &page[..folder.len() + 1])
    };
    let prefix = lang.map(|lang| format!("{lang}/")).unwrap_or_default();
    format!("{}{base}{prefix}{path}", site.trim_end_matches('/'))
}

/// Translate the site in `options`: `load(from, to)` gives the translation of a
/// language (called only for a language with something new to translate),
/// `progress` hears what is going on.
pub fn translate_site(
    options: &SiteOptions,
    load: &dyn Fn(&str, &str) -> Result<Translation, String>,
    progress: &dyn Fn(&str),
) -> Result<Vec<LanguageReport>, String> {
    let from = options.from.as_str();
    if !valid_lang(from) {
        return Err(format!("not a language code: {from:?}"));
    }
    if options.to.is_empty() {
        return Err("no language to translate into".to_string());
    }
    if !["names", "flags", "both"].contains(&options.switch_style.as_str()) {
        return Err(format!(
            "the switch style is names, flags or both, not {:?}",
            options.switch_style
        ));
    }
    for lang in &options.to {
        if !valid_lang(lang) {
            return Err(format!("not a language code: {lang:?}"));
        }
        if lang == from {
            return Err(format!("{lang} is the language of the site"));
        }
    }
    let mut targets: Vec<String> = Vec::new();
    for lang in &options.to {
        if !targets.contains(lang) {
            targets.push(lang.clone());
        }
    }
    let base = base_path(&options.base);
    let memory = read_memory(&options.memory_dir, from)?;
    let corrections = read_corrections(&options.memory_dir)?;
    // The language folders of this run and of earlier ones are output, not
    // pages to translate.
    let outputs: Vec<String> = targets
        .iter()
        .chain(memory.keys())
        .chain(corrections.keys())
        .cloned()
        .collect();
    let list = pages(&options.dir, &outputs)?;
    if list.is_empty() {
        return Err(format!("no HTML page in {}", options.dir.display()));
    }
    let page_set: HashSet<String> = list.iter().cloned().collect();
    let sources: Vec<(String, String)> = list
        .iter()
        .map(|page| {
            let path = options.dir.join(page);
            std::fs::read_to_string(&path)
                .map(|html| (page.clone(), html))
                .map_err(|error| format!("{}: {error}", path.display()))
        })
        .collect::<Result<_, _>>()?;
    let svelte_kit = |html: &str| html.contains("__sveltekit") || html.contains("data-sveltekit-");

    // The languages left out of this run keep their memory.
    let mut next_memory: Memory = memory
        .iter()
        .filter(|(lang, _)| !targets.contains(lang))
        .map(|(lang, entries)| (lang.clone(), entries.clone()))
        .collect();
    let mut reports = Vec::new();

    // The language switch: its configuration, and where each page finds it.
    let languages: Vec<String> = std::iter::once(from.to_string())
        .chain(targets.iter().cloned())
        .collect();
    let switch_setup: Option<(String, String)> = match (&options.remote, &options.site_url) {
        _ if !options.switch => None,
        (Some(remote), _) => Some((remote.origin.clone(), remote.target.clone())),
        (None, Some(site)) => {
            let root = format!("{}{base}", site.trim_end_matches('/'));
            Some((
                root.trim_end_matches('/').to_string(),
                format!("{root}{{lang}}"),
            ))
        }
        (None, None) => None,
    };
    let switch_src = |lang: &str| -> Option<String> {
        let (origin, target) = switch_setup.as_ref()?;
        Some(match &options.remote {
            Some(_) => format!(
                "{}/{SWITCH_FILE}",
                target.replace("{lang}", lang).trim_end_matches('/')
            ),
            None => format!("{origin}/{SWITCH_FILE}"),
        })
    };

    // A site read from its address: its pages by path, for links between them.
    let read: HashMap<String, String> = options
        .remote
        .iter()
        .flat_map(|remote| {
            let pages = remote.pages.values().map(|path| (path, path));
            pages
                .chain(remote.aliases.iter())
                .map(|(from, path)| (Remote::key(from), path.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    let rewrite = |url: &str, link: bool, page: &str, lang: &str| -> Option<String> {
        match &options.remote {
            Some(remote) => remote.rewrite(url, link, page, lang, &read),
            None => rewrite_url(url, link, page, lang, &base, &page_set),
        }
    };
    let alternates = |page: &str| -> Option<Vec<(String, String)>> {
        if let Some(remote) = &options.remote {
            let path = remote.pages.get(page)?;
            let original = format!("{}{path}", remote.origin);
            let mut links = vec![(from.to_string(), original.clone())];
            for lang in &targets {
                links.push((lang.clone(), format!("{}{path}", remote.target_for(lang))));
            }
            links.push(("x-default".to_string(), original));
            return Some(links);
        }
        let site = options.site_url.as_deref()?;
        let mut links = vec![(from.to_string(), page_url(site, &base, None, page))];
        for lang in &targets {
            links.push((lang.clone(), page_url(site, &base, Some(lang), page)));
        }
        links.push(("x-default".to_string(), page_url(site, &base, None, page)));
        Some(links)
    };

    for (done, lang) in targets.iter().enumerate() {
        let started = Instant::now();
        let mut report = LanguageReport {
            lang: lang.clone(),
            pages: sources.len(),
            ..LanguageReport::default()
        };
        let mut units: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (_, html) in &sources {
            for unit in Page::parse(html).units() {
                if seen.insert(unit.clone()) {
                    units.push(unit);
                }
            }
        }
        report.fragments = units.len();
        let fixed = corrections.get(lang);
        let known = memory.get(lang);
        let mut translations: HashMap<String, String> = HashMap::new();
        let mut kept: BTreeMap<String, String> = BTreeMap::new();
        let mut missing: Vec<&str> = Vec::new();
        for unit in &units {
            if let Some(text) = fixed.and_then(|fixed| fixed.get(unit)) {
                translations.insert(unit.clone(), text.clone());
                report.corrected += 1;
            } else if let Some(text) = known.and_then(|known| known.get(unit)) {
                translations.insert(unit.clone(), text.clone());
                kept.insert(unit.clone(), text.clone());
                report.remembered += 1;
            } else {
                missing.push(unit);
            }
        }
        if !missing.is_empty() {
            progress(&format!("{lang}: loading the {from}→{lang} model"));
            let translation = load(from, lang)?;
            progress(&format!("{lang}: translating {} fragments", missing.len()));
            let done = translate_fragments(&translation, &missing);
            for (unit, text) in missing.iter().zip(done) {
                translations.insert(unit.to_string(), text.clone());
                kept.insert(unit.to_string(), text);
            }
            report.translated = missing.len();
        }
        next_memory.insert(lang.clone(), kept);
        // Saved now, with what the languages still to come had: a failure
        // further on loses nothing.
        let mut saved = next_memory.clone();
        for later in &targets[done + 1..] {
            if let Some(entries) = memory.get(later) {
                saved.insert(later.clone(), entries.clone());
            }
        }
        write_file(
            &options.memory_dir.join(MEMORY_FILE),
            &memory_json(from, &saved),
        )?;

        for (page_path, html) in &sources {
            let page = Page::parse(html);
            page.translate(&translations, lang)
                .map_err(|error| format!("{page_path}: {error}"))?;
            page.rewrite_urls(&|tag, attribute, value| {
                // A `<link>` to a page (canonical, alternate) leads to it in
                // the language; one to a file (a stylesheet) reaches the file.
                let link = matches!(
                    (tag, attribute),
                    ("a" | "area" | "link", "href") | ("form", "action")
                );
                if attribute == "srcset" {
                    return Some(rewrite_srcset(value, &|url| {
                        rewrite(url, false, page_path, lang)
                    }));
                }
                rewrite(value, link, page_path, lang)
            });
            page.rewrite_styles(&|css| {
                rewrite_css_urls(css, &|url| rewrite(url, false, page_path, lang))
            });
            // The page's own address names the translated page.
            page.rewrite_own_address(&|url| {
                if options.remote.is_some() {
                    return rewrite(url, true, page_path, lang);
                }
                let site = options
                    .site_url
                    .as_deref()
                    .map(|site| site.trim_end_matches('/'));
                match site.and_then(|site| url.strip_prefix(site).map(|path| (site, path))) {
                    Some((site, path)) if path.is_empty() || path.starts_with('/') => {
                        let path = if path.is_empty() { "/" } else { path };
                        rewrite_url(path, true, page_path, lang, &base, &page_set)
                            .map(|path| format!("{site}{path}"))
                    }
                    _ => rewrite_url(url, true, page_path, lang, &base, &page_set),
                }
            });
            if let Some(links) = alternates(page_path) {
                page.set_alternates(&links);
            }
            if svelte_kit(html) {
                page.set_body_attribute("data-sveltekit-reload", "");
                // SvelteKit's start-up script imports its files by relative path.
                page.rewrite_inline_scripts(&|code| {
                    rewrite_relative_strings(code, &|path| rewrite(path, false, page_path, lang))
                });
            }
            if let Some(src) = switch_src(lang) {
                page.add_script(&src);
            }
            let out = options
                .remote
                .as_ref()
                .map_or(&options.dir, |remote| &remote.out);
            write_file(&out.join(lang).join(page_path), &page.html())?;
        }
        if let (Some((origin, target)), Some(remote)) = (&switch_setup, &options.remote) {
            let script = switch_script(options, &languages, origin, target, Some(&read));
            write_file(&remote.out.join(lang).join(SWITCH_FILE), &script)?;
        }
        report.seconds = started.elapsed().as_secs_f64();
        progress(&format!(
            "{lang}: {} pages, {} fragments ({} translated, {} from memory, {} corrected) in {:.1} s",
            report.pages, report.fragments, report.translated, report.remembered, report.corrected, report.seconds
        ));
        reports.push(report);
    }

    // The originals of a site read from its address stay where they are: its
    // owner adds the switch to them, with the line given here.
    if options.site_url.is_some() && options.remote.is_none() {
        for (page_path, html) in &sources {
            let page = Page::parse(html);
            if let Some(links) = alternates(page_path) {
                page.set_alternates(&links);
            }
            if let Some(src) = switch_src(from) {
                page.add_script(&src);
            }
            write_file(&options.dir.join(page_path), &page.html())?;
        }
        if let Some((origin, target)) = &switch_setup {
            write_file(
                &options.dir.join(SWITCH_FILE),
                &switch_script(options, &languages, origin, target, None),
            )?;
        }
    }
    if options.remote.is_some() {
        if let Some(src) = targets.first().and_then(|lang| switch_src(lang)) {
            progress(&format!(
                "add this line to every page of the original site, for the language switch and the redirect:\n  <script src=\"{src}\" defer></script>"
            ));
        }
    }
    write_file(
        &options.memory_dir.join(MEMORY_FILE),
        &memory_json(from, &next_memory),
    )?;
    Ok(reports)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pages: &[&str]) -> HashSet<String> {
        pages.iter().map(|page| page.to_string()).collect()
    }

    #[test]
    fn links_to_pages_stay_in_the_language_and_files_stay_reachable() {
        let pages = set(&["index.html", "about.html", "blog/index.html", "blog/a.html"]);
        let at = |url, link, page| rewrite_url(url, link, page, "en", "/", &pages);
        assert_eq!(
            at("/about", true, "index.html").as_deref(),
            Some("/en/about")
        );
        assert_eq!(
            at("/blog/?p=2#top", true, "index.html").as_deref(),
            Some("/en/blog/?p=2#top")
        );
        assert_eq!(at("/", true, "blog/a.html").as_deref(), Some("/en/"));
        assert_eq!(at("/logo.png", false, "index.html"), None);
        assert_eq!(at("/guide.pdf", true, "index.html"), None);
        assert_eq!(at("a.html", true, "blog/index.html"), None);
        assert_eq!(at("../about.html", true, "blog/a.html"), None);
        assert_eq!(
            at("img/x.png", false, "blog/a.html").as_deref(),
            Some("../../blog/img/x.png")
        );
        assert_eq!(
            at("style.css", false, "index.html").as_deref(),
            Some("../style.css")
        );
        assert_eq!(
            at("guide.pdf", true, "index.html").as_deref(),
            Some("../guide.pdf")
        );
        assert_eq!(at("https://example.com/about", true, "index.html"), None);
        assert_eq!(at("mailto:hi@example.com", true, "index.html"), None);
        assert_eq!(at("#top", true, "index.html"), None);
        assert_eq!(at("//cdn.example.com/x.js", false, "index.html"), None);
    }

    #[test]
    fn a_site_under_a_path_keeps_it() {
        let pages = set(&["index.html", "about.html"]);
        let base = base_path("docs");
        assert_eq!(base, "/docs/");
        assert_eq!(
            rewrite_url("/docs/about", true, "index.html", "de", &base, &pages).as_deref(),
            Some("/docs/de/about")
        );
        assert_eq!(
            rewrite_url("/other/about", true, "index.html", "de", &base, &pages),
            None
        );
    }

    #[test]
    fn the_paths_of_a_start_up_script_follow_the_copy() {
        let pages = set(&["index.html", "blog/a.html"]);
        let code = r#"base: new URL(".", location).pathname, import("./_app/start.js"); import('../_app/app.js'); x = "./not/closed"#;
        let out = rewrite_relative_strings(code, &|path| {
            rewrite_url(path, false, "blog/a.html", "fr", "/", &pages)
        })
        .expect("changed");
        assert_eq!(
            out,
            r#"base: new URL(".", location).pathname, import("../../blog/_app/start.js"); import('../../_app/app.js'); x = "./not/closed"#
        );
        assert_eq!(rewrite_relative_strings("var a = 1;", &|_| None), None);
    }

    #[test]
    fn srcset_and_css_urls_follow_the_copy() {
        let pages = set(&["index.html"]);
        let rewrite = |url: &str| rewrite_url(url, false, "index.html", "fr", "/", &pages);
        assert_eq!(
            rewrite_srcset(
                "img/a.png 1x, data:image/png;base64,AAAA 2x,img/b.png",
                &rewrite
            ),
            "../img/a.png 1x, data:image/png;base64,AAAA 2x, ../img/b.png"
        );
        assert_eq!(
            rewrite_css_urls(
                "background:url(img/x.png) no-repeat; mask: url('/m.svg'); x: url(\"y.png\")",
                &rewrite
            )
            .as_deref(),
            Some(
                "background:url(../img/x.png) no-repeat; mask: url('/m.svg'); x: url(\"../y.png\")"
            )
        );
        assert_eq!(rewrite_css_urls("color: red", &rewrite), None);
    }

    #[test]
    fn encoded_page_names_are_pages_and_bases_end_at_a_slash() {
        let pages = set(&["index.html", "my page.html", "about.html"]);
        assert_eq!(
            rewrite_url("/my%20page", true, "index.html", "fr", "/", &pages).as_deref(),
            Some("/fr/my%20page")
        );
        let base = base_path("/docs");
        assert_eq!(
            rewrite_url("/docsearch/about", true, "index.html", "fr", &base, &pages),
            None
        );
        assert_eq!(
            rewrite_url("/docs", true, "index.html", "fr", &base, &pages).as_deref(),
            Some("/docs/fr/")
        );
    }

    #[test]
    fn page_addresses_drop_index_html() {
        assert_eq!(
            page_url("https://example.com", "/", None, "myindex.html"),
            "https://example.com/myindex.html"
        );
        assert_eq!(
            page_url("https://example.com/", "/", None, "index.html"),
            "https://example.com/"
        );
        assert_eq!(
            page_url("https://example.com", "/", Some("de"), "blog/index.html"),
            "https://example.com/de/blog/"
        );
        assert_eq!(
            page_url("https://example.com", "/docs/", Some("de"), "about.html"),
            "https://example.com/docs/de/about.html"
        );
    }

    #[test]
    fn the_memory_round_trips_through_json() {
        let mut memory = Memory::new();
        memory.insert(
            "en".to_string(),
            BTreeMap::from([(
                "Bonjour \"<b>toi</b>\"\n".to_string(),
                "Hello \\ you\t".to_string(),
            )]),
        );
        memory.insert("de".to_string(), BTreeMap::new());
        let json = memory_json("fr", &memory);
        let value: JsonValue = json.parse().expect("valid JSON");
        let JsonValue::Object(fields) = &value else {
            panic!("an object")
        };
        assert!(matches!(fields.get("from"), Some(JsonValue::String(from)) if from == "fr"));
        let read =
            languages_of(&fields["translations"], Path::new("memory.json")).expect("languages");
        assert_eq!(read, memory);
    }
}
