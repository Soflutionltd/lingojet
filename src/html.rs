//! HTML translation (feature `html`): translate a page and keep its markup.
//!
//! A page is cut into *runs*: the stretches of text and inline elements (`a`,
//! `strong`, `em`, `span`...) between block elements (`p`, `h1`, `li`, `div`...).
//! Each run is translated sentence by sentence, whole, so the model reads
//! "Read our terms first." and not "Read", "our terms" and "first." apart. The
//! inline elements are then put back around the words they covered: each word
//! of the translation goes where the model's attention (the soft alignment of
//! [`Engine::translate_aligned`]) says it came from, as Firefox does. A pivot
//! (French to Russian through English) chains the two alignments.
//!
//! Left as they are: `script`, `style`, `template`, `pre`, `textarea`, and
//! anything marked `translate="no"` or `class="notranslate"`. Code (`code`,
//! `kbd`, `samp`, `var`), media and form fields inside a run keep their place,
//! untranslated. Translated as plain text: the `title`, `alt`, `placeholder`
//! and `aria-label` attributes, the value of buttons, the page title, its
//! description and its social previews (`og:`, `twitter:`).
//!
//! Translation goes in two steps, so that a caller can keep a translation
//! memory in between: [`Page::units`] lists the fragments of a page to
//! translate (HTML, the same for the same text on every page),
//! [`translate_fragments`] translates the ones the caller does not have yet,
//! and [`Page::translate`] writes them into the page.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use dom_query::{Document, NodeRef};

use crate::engine::{Engine, Translation};

/// Elements whose content is never translated, nor looked into.
pub(crate) const SKIPPED: &[&str] = &["script", "style", "template", "pre", "textarea", "head"];

/// Elements kept whole inside a run: their content is not translated.
pub(crate) const ATOMIC: &[&str] = &[
    "code", "kbd", "samp", "var", "img", "picture", "svg", "math", "canvas", "video", "audio",
    "iframe", "object", "embed", "input", "select", "wbr", "ruby", "meter", "progress",
];

/// Atomic elements whose text the model still reads, for the sentence to make
/// sense ("Run `npm install` now"), before the element goes back unchanged.
pub(crate) const READ_ALOUD: &[&str] = &["code", "kbd", "samp", "var"];

/// Elements that sit inside a line of text.
pub(crate) const INLINE: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "cite", "data", "del", "dfn", "em", "font", "i", "ins",
    "label", "mark", "q", "s", "small", "span", "strong", "sub", "sup", "time", "u",
];

/// Attributes translated wherever they appear.
pub(crate) const TEXT_ATTRIBUTES: &[&str] = &["title", "alt", "placeholder", "aria-label"];

/// `<meta name=...>` and `<meta property=...>` whose `content` is translated.
pub(crate) const TEXT_METAS: &[&str] = &[
    "description",
    "og:title",
    "og:description",
    "twitter:title",
    "twitter:description",
];

/// Languages written right to left.
pub(crate) const RIGHT_TO_LEFT: &[&str] = &["ar", "fa", "he", "ur", "ps", "sd", "yi", "dv", "ckb"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Left untouched, content included.
    Skip,
    /// Kept whole inside a run.
    Atomic,
    /// Part of a run, its text translated.
    Inline,
    /// A line break: it ends a run.
    Break,
    /// Holds runs of its own.
    Block,
}

fn name_of(node: &NodeRef) -> String {
    node.node_name()
        .map(|name| name.to_ascii_lowercase())
        .unwrap_or_default()
}

fn untranslatable(node: &NodeRef) -> bool {
    node.attr("translate")
        .is_some_and(|value| value.eq_ignore_ascii_case("no"))
        || node.has_class("notranslate")
}

/// How deep [`inline_inside`] looks: an inline element nested deeper is taken
/// as a block, which keeps a hostile page linear to read.
const MAX_INLINE_DEPTH: usize = 32;

fn kind(node: &NodeRef) -> Kind {
    kind_within(node, MAX_INLINE_DEPTH)
}

fn kind_within(node: &NodeRef, depth: usize) -> Kind {
    let name = name_of(node);
    let name = name.as_str();
    if SKIPPED.contains(&name) {
        return Kind::Skip;
    }
    if name == "br" {
        return Kind::Break;
    }
    if ATOMIC.contains(&name) {
        return Kind::Atomic;
    }
    let inline = INLINE.contains(&name);
    if untranslatable(node) {
        return if inline { Kind::Atomic } else { Kind::Skip };
    }
    if inline && inline_inside(node, depth) {
        Kind::Inline
    } else {
        Kind::Block
    }
}

/// Whether everything inside `node` can sit in a line of text, looking
/// `depth` levels down at most.
fn inline_inside(node: &NodeRef, depth: usize) -> bool {
    depth > 0
        && node.children().iter().all(|child| {
            !child.is_element()
                || matches!(
                    kind_within(child, depth - 1),
                    Kind::Inline | Kind::Atomic | Kind::Break
                )
        })
}

/// ASCII whitespace, the only kind HTML collapses.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// `text` with each run of ASCII whitespace made one space, as a browser shows it.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if is_space(c) {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

fn escape_attribute(value: &str) -> String {
    escape_text(value).replace('"', "&quot;")
}

/// Text from `escape_text` (or from a translation of it) back to plain text.
fn unescape_text(html: &str) -> String {
    html.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

/// The fragment that stands for a plain text (an attribute, the page title).
fn text_unit(text: &str) -> Option<String> {
    let text = collapse(text);
    let text = text.trim_matches(' ');
    (!text.is_empty()).then(|| escape_text(text))
}

fn has_text(node: &NodeRef) -> bool {
    if node.is_text() {
        return node.text().chars().any(|c| !is_space(c));
    }
    node.is_element() && kind(node) == Kind::Inline && node.children().iter().any(has_text)
}

/// The runs inside `container`, in order, each the nodes it is made of.
fn runs<'a>(container: &NodeRef<'a>, out: &mut Vec<Vec<NodeRef<'a>>>) {
    let mut run: Vec<NodeRef<'a>> = Vec::new();
    let flush = |run: &mut Vec<NodeRef<'a>>, out: &mut Vec<Vec<NodeRef<'a>>>| {
        if run.iter().any(has_text) {
            out.push(std::mem::take(run));
        } else {
            run.clear();
        }
    };
    for child in container.children() {
        if child.is_text() || child.is_comment() {
            run.push(child);
        } else if child.is_element() {
            match kind(&child) {
                Kind::Inline | Kind::Atomic => run.push(child),
                Kind::Break | Kind::Skip => flush(&mut run, out),
                Kind::Block => {
                    flush(&mut run, out);
                    runs(&child, out);
                }
            }
        }
    }
    flush(&mut run, out);
}

/// Serialize the nodes of a run as the fragment that stands for it: text with
/// its whitespace collapsed, inline elements rebuilt, atomic ones as they are.
fn serialize(node: &NodeRef, out: &mut String) {
    if node.is_text() {
        out.push_str(&escape_text(&collapse(&node.text())));
    } else if node.is_element() && kind(node) == Kind::Inline {
        let name = name_of(node);
        out.push('<');
        out.push_str(&name);
        for attribute in node.attrs() {
            out.push(' ');
            out.push_str(&attribute.name.local);
            out.push_str("=\"");
            out.push_str(&escape_attribute(&attribute.value));
            out.push('"');
        }
        out.push('>');
        for child in node.children() {
            serialize(&child, out);
        }
        out.push_str("</");
        out.push_str(&name);
        out.push('>');
    } else {
        out.push_str(&node.html());
    }
}

/// The fragment of a run, and the whitespace around it in the page.
fn run_unit(run: &[NodeRef]) -> (String, String, String) {
    let mut fragment = String::new();
    for node in run {
        serialize(node, &mut fragment);
    }
    let edge = |node: Option<&NodeRef>, leading: bool| -> String {
        let Some(node) = node.filter(|node| node.is_text()) else {
            return String::new();
        };
        let text = node.text();
        let kept = if leading {
            text.trim_start_matches(is_space)
        } else {
            text.trim_end_matches(is_space)
        };
        let spaces = text.len() - kept.len();
        if leading {
            text[..spaces].to_string()
        } else {
            text[text.len() - spaces..].to_string()
        }
    };
    let lead = edge(run.first(), true);
    let trail = edge(run.last(), false);
    (fragment.trim_matches(' ').to_string(), lead, trail)
}

/// Where a plain-text unit sits in a page.
enum TextSlot {
    Attribute(&'static str),
    Title,
}

/// The elements whose attributes or text are translated as plain text, with
/// their unit, outside the skipped parts of the page.
fn text_units<'a>(doc: &'a Document) -> Vec<(NodeRef<'a>, TextSlot, String)> {
    let mut out = Vec::new();
    for title in doc.select("head > title").nodes() {
        if let Some(unit) = text_unit(&title.text()) {
            out.push((*title, TextSlot::Title, unit));
        }
    }
    for meta in doc.select("meta[content]").nodes() {
        let key = meta
            .attr("name")
            .or_else(|| meta.attr("property"))
            .map(|key| key.to_ascii_lowercase())
            .unwrap_or_default();
        if TEXT_METAS.contains(&key.as_str()) {
            if let Some(unit) = meta.attr("content").and_then(|value| text_unit(&value)) {
                out.push((*meta, TextSlot::Attribute("content"), unit));
            }
        }
    }
    let Some(body) = root(doc) else {
        return out;
    };
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        if !node.is_element() || matches!(kind(&node), Kind::Skip) || untranslatable(&node) {
            continue;
        }
        for name in TEXT_ATTRIBUTES {
            if let Some(unit) = node.attr(name).and_then(|value| text_unit(&value)) {
                out.push((node, TextSlot::Attribute(name), unit));
            }
        }
        let button = name_of(&node) == "input"
            && node.attr("type").is_some_and(|kind| {
                ["submit", "button", "reset"].contains(&kind.to_ascii_lowercase().as_str())
            });
        if button {
            if let Some(unit) = node.attr("value").and_then(|value| text_unit(&value)) {
                out.push((node, TextSlot::Attribute("value"), unit));
            }
        }
        let mut children = node.element_children();
        children.reverse();
        stack.extend(children);
    }
    out
}

/// An HTML page to translate.
pub struct Page {
    doc: Document,
}

/// Where the text of a document is: its `<body>`, or for a fragment (which
/// has none) its root.
fn root(doc: &Document) -> Option<NodeRef<'_>> {
    let body = doc.select("body").nodes().first().copied();
    body.or_else(|| doc.select("html").nodes().first().copied())
}

impl Page {
    /// Parse a whole page (a fragment gets the `html`, `head` and `body` a
    /// browser would give it).
    pub fn parse(html: &str) -> Page {
        Page {
            doc: Document::from(html),
        }
    }

    fn runs(&self) -> Vec<Vec<NodeRef<'_>>> {
        let mut out = Vec::new();
        if let Some(body) = root(&self.doc) {
            runs(&body, &mut out);
        }
        out
    }

    /// The fragments of the page to translate, in order (repeats included).
    pub fn units(&self) -> Vec<String> {
        let mut units: Vec<String> = self
            .runs()
            .iter()
            .map(|run| run_unit(run).0)
            .filter(|unit| !unit.is_empty())
            .collect();
        units.extend(text_units(&self.doc).into_iter().map(|(_, _, unit)| unit));
        units
    }

    /// Put the translations of the page's [`units`](Page::units) in place and
    /// mark the page as written in `lang` (`lang`, and `dir` for a language
    /// written right to left). Fails, changing nothing, when a unit has no
    /// translation.
    pub fn translate(
        &self,
        translations: &HashMap<String, String>,
        lang: &str,
    ) -> Result<(), String> {
        let missing = self
            .units()
            .into_iter()
            .find(|unit| !translations.contains_key(unit));
        if let Some(unit) = missing {
            return Err(format!("no translation for {unit:?}"));
        }
        for run in self.runs() {
            let (unit, lead, trail) = run_unit(&run);
            if unit.is_empty() {
                continue;
            }
            let first = &run[0];
            first.before_html(format!("{lead}{}{trail}", translations[&unit]));
            for node in &run {
                node.remove_from_parent();
            }
        }
        // After the runs: the elements they bring back carry their attributes
        // untranslated, as the ones around them still do.
        for (node, slot, unit) in text_units(&self.doc) {
            let Some(text) = translations.get(&unit) else {
                return Err(format!("no translation for {unit:?}"));
            };
            let text = unescape_text(text);
            match slot {
                TextSlot::Attribute(name) => node.set_attr(name, &text),
                TextSlot::Title => node.set_text(text),
            }
        }
        let root = self.doc.html_root();
        root.set_attr("lang", lang);
        let primary = lang.split(['-', '_']).next().unwrap_or(lang);
        if RIGHT_TO_LEFT.contains(&primary) {
            root.set_attr("dir", "rtl");
        } else if root.attr("dir").is_some() {
            root.set_attr("dir", "ltr");
        }
        Ok(())
    }

    /// Change URLs in the page: `rewrite(tag, attribute, value)` returns the new
    /// value of a `href`, `src`, `srcset`, `poster` or `action`, or `None` to
    /// leave it.
    pub fn rewrite_urls(&self, rewrite: &dyn Fn(&str, &str, &str) -> Option<String>) {
        for attribute in ["href", "src", "srcset", "poster", "action"] {
            for node in self.doc.select(&format!("[{attribute}]")).nodes() {
                let tag = name_of(node);
                let Some(value) = node.attr(attribute) else {
                    continue;
                };
                if let Some(new) = rewrite(&tag, attribute, &value) {
                    node.set_attr(attribute, &new);
                }
            }
        }
    }

    /// Set the page's alternate languages (`<link rel="alternate" hreflang>`),
    /// replacing any it had.
    pub fn set_alternates(&self, alternates: &[(String, String)]) {
        for link in self.doc.select("link[rel=alternate][hreflang]").nodes() {
            link.remove_from_parent();
        }
        let Some(head) = self.doc.select("head").nodes().first().copied() else {
            return;
        };
        let links: String = alternates
            .iter()
            .map(|(lang, href)| {
                format!(
                    "<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">",
                    escape_attribute(lang),
                    escape_attribute(href)
                )
            })
            .collect();
        head.append_html(links);
    }

    /// Change the CSS of `style` attributes and `<style>` elements:
    /// `rewrite(css)` returns the new CSS, or `None` to leave it.
    pub fn rewrite_styles(&self, rewrite: &dyn Fn(&str) -> Option<String>) {
        for node in self.doc.select("[style]").nodes() {
            let Some(css) = node.attr("style") else {
                continue;
            };
            if let Some(new) = rewrite(&css) {
                node.set_attr("style", &new);
            }
        }
        for style in self.doc.select("style").nodes() {
            if let Some(new) = rewrite(&style.text()) {
                style.set_text(new);
            }
        }
    }

    /// Change the page's own address (`<link rel="canonical">`,
    /// `<meta property="og:url">`): `rewrite(url)` returns the new one, or
    /// `None` to leave it.
    pub fn rewrite_own_address(&self, rewrite: &dyn Fn(&str) -> Option<String>) {
        for link in self.doc.select("link[rel=canonical][href]").nodes() {
            if let Some(new) = link.attr("href").and_then(|url| rewrite(&url)) {
                link.set_attr("href", &new);
            }
        }
        for meta in self
            .doc
            .select("meta[property=\"og:url\"][content]")
            .nodes()
        {
            if let Some(new) = meta.attr("content").and_then(|url| rewrite(&url)) {
                meta.set_attr("content", &new);
            }
        }
    }

    /// Change the code of the inline scripts (those without `src`):
    /// `rewrite(code)` returns the new code, or `None` to leave it.
    pub fn rewrite_inline_scripts(&self, rewrite: &dyn Fn(&str) -> Option<String>) {
        for script in self.doc.select("script:not([src])").nodes() {
            if let Some(code) = rewrite(&script.text()) {
                script.set_text(code);
            }
        }
    }

    /// Add a script to the page's `<head>` (deferred), unless one with that
    /// address is there already.
    pub fn add_script(&self, src: &str) {
        let present = self
            .doc
            .select("script[src]")
            .nodes()
            .iter()
            .any(|script| script.attr("src").is_some_and(|value| &*value == src));
        if present {
            return;
        }
        if let Some(head) = self.doc.select("head").nodes().first() {
            head.append_html(format!(
                "<script src=\"{}\" defer></script>",
                escape_attribute(src)
            ));
        }
    }

    /// Set an attribute on `<body>` (`data-sveltekit-reload`, say).
    pub fn set_body_attribute(&self, name: &str, value: &str) {
        for body in self.doc.select("body").nodes() {
            body.set_attr(name, value);
        }
    }

    /// The page as HTML.
    pub fn html(&self) -> String {
        self.doc.html().to_string()
    }
}

/// Translate one page whole, with no memory: the units, then the page.
pub fn translate_page(translation: &Translation, html: &str, lang: &str) -> Result<String, String> {
    let page = Page::parse(html);
    translate_parsed(translation, &page, lang)?;
    Ok(page.html())
}

/// Translate a parsed page or fragment in place, with no memory.
fn translate_parsed(translation: &Translation, page: &Page, lang: &str) -> Result<(), String> {
    let mut units = page.units();
    units.sort();
    units.dedup();
    let sources: Vec<&str> = units.iter().map(String::as_str).collect();
    let translated = translate_fragments(translation, &sources);
    let translations: HashMap<String, String> = units.into_iter().zip(translated).collect();
    page.translate(&translations, lang)
}

/// The tags of `html`, lower case, in order: what a parser would open, never
/// a `<` in text, in a comment, in an attribute value or in the text of a
/// script or style. Stops after `limit` tags.
fn tags(html: &str, limit: usize) -> Vec<String> {
    let bytes = html.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() && found.len() < limit {
        if bytes[at] != b'<' {
            at += 1;
            continue;
        }
        if html[at..].starts_with("<!--") {
            at = html[at..]
                .find("-->")
                .map_or(bytes.len(), |end| at + end + 3);
            continue;
        }
        let name_start = at + 1 + usize::from(bytes.get(at + 1) == Some(&b'!'));
        let name_end = bytes[name_start..]
            .iter()
            .position(|byte| !byte.is_ascii_alphanumeric())
            .map_or(bytes.len(), |length| name_start + length);
        if name_end == name_start {
            at += 1;
            continue;
        }
        let name = html[name_start..name_end].to_ascii_lowercase();
        // The rest of the tag, quoted attribute values included.
        let mut quote = None;
        at = name_end;
        while at < bytes.len() {
            match (quote, bytes[at]) {
                (None, b'"' | b'\'') => quote = Some(bytes[at]),
                (Some(open), byte) if byte == open => quote = None,
                (None, b'>') => break,
                _ => {}
            }
            at += 1;
        }
        at += 1;
        // The text of a script or style is not markup.
        if matches!(name.as_str(), "script" | "style" | "textarea" | "title") {
            let close = format!("</{name}");
            at = html[at.min(bytes.len())..]
                .to_ascii_lowercase()
                .find(&close)
                .map_or(bytes.len(), |end| at + end);
        }
        found.push(if html[..name_start].ends_with('!') {
            format!("!{name}")
        } else {
            name
        });
    }
    found
}

/// Translate HTML as it comes: a whole page (a doctype, or an `<html>`,
/// `<head>` or `<body>` tag) comes back a whole page, its `lang` set; a
/// fragment (`<p>Hi</p>`, a table row, text) comes back that fragment, with
/// everything it holds (styles, scripts, comments) and not wrapped in a page.
pub fn translate_html(translation: &Translation, html: &str, lang: &str) -> Result<String, String> {
    let all = tags(html, usize::MAX);
    if all
        .iter()
        .any(|tag| matches!(tag.as_str(), "!doctype" | "html" | "head" | "body"))
    {
        return translate_page(translation, html, lang);
    }
    // A table part alone is dropped by an HTML parser: parsed inside a table,
    // then taken back out.
    let first = all
        .iter()
        .find(|tag| !tag.starts_with('!'))
        .map(String::as_str);
    let (open, close, holder) = match first {
        Some("td" | "th") => ("<table><tbody><tr>", "</tr></tbody></table>", Some("tr")),
        Some("tr") => ("<table><tbody>", "</tbody></table>", Some("tbody")),
        Some("tbody" | "thead" | "tfoot" | "caption" | "colgroup") => {
            ("<table>", "</table>", Some("table"))
        }
        Some("col") => ("<table><colgroup>", "</colgroup></table>", Some("colgroup")),
        _ => ("", "", None),
    };
    let page = Page {
        doc: Document::fragment(format!("{open}{html}{close}")),
    };
    translate_parsed(translation, &page, lang)?;
    let holder = page.doc.select(holder.unwrap_or("html")).first();
    Ok(holder.inner_html().to_string())
}

/// An inline element of a fragment.
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    parent: Option<usize>,
}

/// A stretch of a fragment's plain text, or an element kept whole.
struct Piece {
    /// Byte range in the fragment's plain text (empty for an element the
    /// model does not read).
    range: Range<usize>,
    /// The inline elements around it, outermost first.
    stack: Vec<usize>,
    /// The HTML of an element kept whole.
    atomic: Option<String>,
}

enum Job {
    /// Nothing to translate: the pieces as they are.
    Keep,
    /// One stretch of text in one place: translated in a batch.
    Plain(usize),
    /// Several places: translated with the alignment.
    Aligned(usize),
}

struct Sentence {
    range: Range<usize>,
    job: Job,
    /// The pieces in it, in order.
    pieces: Vec<usize>,
    /// The pieces without text placed in it, with their offset in it.
    anchors: Vec<(usize, usize)>,
}

/// A fragment ready to translate.
struct Prepared {
    elements: Vec<Element>,
    pieces: Vec<Piece>,
    plain: String,
    lead: bool,
    trail: bool,
    /// Offsets in `plain` no sentence crosses (a `<br>`, two links side by
    /// side).
    breaks: Vec<usize>,
    sentences: Vec<Sentence>,
}

/// What a sentence to translate with its alignment carries: its text, where
/// each piece starts in it, and where the pieces without text sit.
struct AlignedJob {
    text: String,
    labels: Vec<(usize, usize)>,
    anchors: Vec<(usize, usize)>,
}

fn top_nodes(doc: &Document) -> Vec<NodeRef<'_>> {
    let children = doc.root().children();
    match children.as_slice() {
        [only] if only.is_element() && name_of(only) == "html" => only.children(),
        _ => children,
    }
}

fn push_text(plain: &mut String, text: &str) -> Range<usize> {
    let mut text = collapse(text);
    if (plain.is_empty() || plain.ends_with(' ')) && text.starts_with(' ') {
        text.remove(0);
    }
    let start = plain.len();
    plain.push_str(&text);
    start..plain.len()
}

fn gather(node: &NodeRef, stack: &[usize], prepared: &mut Prepared) {
    if node.is_text() {
        let range = push_text(&mut prepared.plain, &node.text());
        prepared.pieces.push(Piece {
            range,
            stack: stack.to_vec(),
            atomic: None,
        });
        return;
    }
    if node.is_element() && kind(node) == Kind::Inline {
        let id = prepared.elements.len();
        prepared.elements.push(Element {
            name: name_of(node),
            attributes: node
                .attrs()
                .iter()
                .map(|attribute| {
                    (
                        attribute.name.local.to_string(),
                        attribute.value.to_string(),
                    )
                })
                .collect(),
            parent: stack.last().copied(),
        });
        let mut inner = stack.to_vec();
        inner.push(id);
        for child in node.children() {
            gather(&child, &inner, prepared);
        }
        return;
    }
    if node.is_element() && name_of(node) == "br" {
        prepared.breaks.push(prepared.plain.len());
    }
    // Code, and words not to translate (a brand), are read by the model for
    // the sentence to make sense and to find their place, then kept as they are.
    let read = node.is_element()
        && (READ_ALOUD.contains(&name_of(node).as_str())
            || (INLINE.contains(&name_of(node).as_str()) && untranslatable(node)));
    let range = if read {
        push_text(&mut prepared.plain, &node.text())
    } else {
        prepared.plain.len()..prepared.plain.len()
    };
    prepared.pieces.push(Piece {
        range,
        stack: stack.to_vec(),
        atomic: Some(node.html().to_string()),
    });
}

fn segment(text: &str) -> Vec<crate::segment::Span> {
    #[cfg(feature = "icu-segmenter")]
    let segmenter = crate::segment::IcuSegmenter::new();
    #[cfg(not(feature = "icu-segmenter"))]
    let segmenter = crate::segment::BasicSegmenter;
    crate::segment::Segmenter::sentences(&segmenter, text)
}

/// Where two sibling elements meet with nothing between them
/// (`<a>Home</a><a>Blog</a>`), no sentence runs across; nor between links
/// only a space apart in a fragment made of links alone (a menu). Links in a
/// sentence ("Buy the <a>red</a> <a>car</a>") stay in it.
fn sibling_breaks(prepared: &mut Prepared) {
    let worded: Vec<&Piece> = prepared
        .pieces
        .iter()
        .filter(|piece| !piece.range.is_empty())
        .collect();
    let mut breaks = Vec::new();
    for pair in worded.windows(2) {
        let (before, after) = (pair[0], pair[1]);
        let split = before
            .stack
            .iter()
            .zip(&after.stack)
            .take_while(|(a, b)| a == b)
            .count();
        let siblings = split < before.stack.len() && split < after.stack.len();
        if siblings && before.range.end == after.range.start {
            breaks.push(after.range.start);
        }
    }
    let menu = worded.iter().all(|piece| {
        piece
            .stack
            .first()
            .is_some_and(|&top| prepared.elements[top].name == "a")
            || prepared.plain[piece.range.clone()]
                .chars()
                .all(|c| c == ' ')
    });
    for triple in worded.windows(3).filter(|_| menu) {
        let (before, gap, after) = (triple[0], triple[1], triple[2]);
        let blank =
            gap.atomic.is_none() && prepared.plain[gap.range.clone()].chars().all(|c| c == ' ');
        let link = |piece: &Piece| {
            piece.stack.len() > gap.stack.len()
                && piece.stack[..gap.stack.len()] == gap.stack[..]
                && prepared.elements[piece.stack[gap.stack.len()]].name == "a"
        };
        if blank && link(before) && link(after) {
            breaks.push(gap.range.end);
        }
    }
    prepared.breaks.extend(breaks);
    prepared.breaks.sort_unstable();
    prepared.breaks.dedup();
}

/// The sentences of a fragment: the segmenter's, cut at the breaks, and
/// joined where an element kept whole spans two (code holding a ". ").
fn sentence_ranges(prepared: &Prepared) -> Vec<Range<usize>> {
    let plain = &prepared.plain;
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for span in segment(plain) {
        let mut start = span.start;
        let cuts = prepared
            .breaks
            .iter()
            .copied()
            .filter(|&at| span.start < at && at < span.end)
            .chain(std::iter::once(span.end));
        for end in cuts {
            let text = &plain[start..end];
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let offset = text.len() - text.trim_start().len();
                ranges.push(start + offset..start + offset + trimmed.len());
            }
            start = end;
        }
    }
    for piece in &prepared.pieces {
        if piece.atomic.is_none() || piece.range.is_empty() {
            continue;
        }
        let overlapping: Vec<usize> = ranges
            .iter()
            .enumerate()
            .filter(|(_, range)| range.start < piece.range.end && piece.range.start < range.end)
            .map(|(index, _)| index)
            .collect();
        if let (Some(&first), Some(&last)) = (overlapping.first(), overlapping.last()) {
            if first < last {
                let joined = ranges[first].start..ranges[last].end;
                ranges.splice(first..=last, std::iter::once(joined));
            }
        }
    }
    ranges
}

fn prepare(
    fragment: &str,
    plain_jobs: &mut Vec<String>,
    aligned_jobs: &mut Vec<AlignedJob>,
) -> Prepared {
    let doc = Document::fragment(fragment);
    let mut prepared = Prepared {
        elements: Vec::new(),
        pieces: Vec::new(),
        plain: String::new(),
        lead: false,
        trail: false,
        breaks: Vec::new(),
        sentences: Vec::new(),
    };
    for node in top_nodes(&doc) {
        gather(&node, &[], &mut prepared);
    }
    sibling_breaks(&mut prepared);
    // The whitespace around the whole fragment stays outside it, unless an
    // element without text sits beyond it (`Your name <input>`).
    let edge = |at: usize| {
        prepared.pieces.iter().any(|piece| {
            piece.atomic.is_some() && piece.range.is_empty() && piece.range.start == at
        })
    };
    if prepared.plain.ends_with(' ') && !edge(prepared.plain.len()) {
        prepared.plain.pop();
        prepared.trail = true;
    }
    if prepared.plain.starts_with(' ') && !edge(0) {
        prepared.plain.remove(0);
        prepared.lead = true;
        for piece in &mut prepared.pieces {
            piece.range = piece.range.start.saturating_sub(1)..piece.range.end.saturating_sub(1);
        }
        for at in &mut prepared.breaks {
            *at = at.saturating_sub(1);
        }
    }
    let len = prepared.plain.len();
    for piece in &mut prepared.pieces {
        piece.range = piece.range.start.min(len)..piece.range.end.min(len);
    }
    for at in &mut prepared.breaks {
        *at = (*at).min(len);
    }

    let mut sentences: Vec<Sentence> = sentence_ranges(&prepared)
        .into_iter()
        .map(|range| Sentence {
            range,
            job: Job::Keep,
            pieces: Vec::new(),
            anchors: Vec::new(),
        })
        .collect();
    if sentences.is_empty() {
        sentences.push(Sentence {
            range: 0..len,
            job: Job::Keep,
            pieces: Vec::new(),
            anchors: Vec::new(),
        });
    }
    for (index, piece) in prepared.pieces.iter().enumerate() {
        // An element kept whole goes where the words it was read as went, or
        // else before the translation of what followed it.
        if piece.atomic.is_some() {
            let at = piece.range.start;
            let place = sentences
                .iter()
                .position(|sentence| at < sentence.range.end)
                .unwrap_or(sentences.len() - 1);
            let sentence = &mut sentences[place];
            let offset = at.clamp(sentence.range.start, sentence.range.end) - sentence.range.start;
            sentence.anchors.push((offset, index));
        }
        if !piece.range.is_empty() {
            for sentence in &mut sentences {
                if piece.range.start < sentence.range.end && sentence.range.start < piece.range.end
                {
                    sentence.pieces.push(index);
                }
            }
        }
    }
    for sentence in &mut sentences {
        let text = &prepared.plain[sentence.range.clone()];
        let wording = sentence.pieces.iter().any(|&index| {
            let piece = &prepared.pieces[index];
            piece.atomic.is_none()
                && prepared.plain[piece.range.clone()]
                    .chars()
                    .any(|c| !c.is_whitespace())
        });
        sentence.job = if !wording {
            Job::Keep
        } else if sentence.pieces.len() == 1 && sentence.anchors.is_empty() {
            plain_jobs.push(text.to_string());
            Job::Plain(plain_jobs.len() - 1)
        } else {
            let labels = sentence
                .pieces
                .iter()
                .map(|&index| {
                    let start = prepared.pieces[index].range.start.max(sentence.range.start);
                    (start - sentence.range.start, index)
                })
                .collect();
            aligned_jobs.push(AlignedJob {
                text: text.to_string(),
                labels,
                anchors: sentence.anchors.clone(),
            });
            Job::Aligned(aligned_jobs.len() - 1)
        };
    }
    prepared.sentences = sentences;
    prepared
}

/// A translated sentence with, for each target token, the source piece it
/// came from.
struct Projection {
    text: String,
    /// Byte range in `text`, and label of the source it was aligned to.
    tokens: Vec<(Range<usize>, usize)>,
    /// For each anchor: the token it goes before (`tokens.len()`: at the end),
    /// and its label.
    anchors: Vec<(usize, usize)>,
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Byte offset of each UTF-16 offset of `text` (the next char boundary for an
/// offset inside a surrogate pair).
fn byte_at_utf16(text: &str) -> Vec<usize> {
    let mut map = Vec::with_capacity(text.len() + 1);
    for (byte, c) in text.char_indices() {
        for _ in 0..c.len_utf16() {
            map.push(byte);
        }
    }
    map.push(text.len());
    map
}

/// Translate `text` with `engine` and label each target token with the label of
/// the source text it was aligned to: `labels` are (byte offset in `text`
/// where a label starts, label), in order; `anchors` are (byte offset, label)
/// of points without text. `None` when the sentence is longer than the model's
/// window (the aligned path does not wrap).
fn project(
    engine: &Engine,
    text: &str,
    labels: &[(usize, usize)],
    anchors: &[(usize, usize)],
) -> Option<Projection> {
    let aligned = engine.translate_aligned(text);
    let sources = aligned.source_tokens.len().checked_sub(1)?;
    if sources > crate::segment::MAX_SOURCE_TOKENS || labels.is_empty() {
        return None;
    }
    let normalized = |byte: usize| {
        if byte == 0 {
            0
        } else {
            utf16_len(&engine.normalize_source(&text[..byte]))
        }
    };
    let starts: Vec<(usize, usize)> = labels
        .iter()
        .map(|&(byte, label)| (normalized(byte), label))
        .collect();
    let source_label: Vec<usize> = aligned.source_tokens[..sources]
        .iter()
        .map(|token| {
            let middle = token.begin + token.end;
            starts
                .iter()
                .rev()
                .find(|(start, _)| 2 * start <= middle)
                .unwrap_or(&starts[0])
                .1
        })
        .collect();

    let mut targets = aligned.target_tokens.len();
    let end16 = utf16_len(&aligned.target_text);
    if aligned
        .target_tokens
        .last()
        .is_some_and(|token| token.begin == token.end && token.end == end16)
    {
        targets -= 1;
    }
    let bytes = byte_at_utf16(&aligned.target_text);
    let mut origin = Vec::with_capacity(targets);
    let mut tokens = Vec::with_capacity(targets);
    for (token, row) in aligned.target_tokens[..targets]
        .iter()
        .zip(&aligned.alignments)
    {
        let source = (0..sources)
            .max_by(|&a, &b| row[a].total_cmp(&row[b]).then(b.cmp(&a)))
            .unwrap_or(0);
        origin.push(source);
        let label = source_label.get(source).copied().unwrap_or(starts[0].1);
        tokens.push((bytes[token.begin]..bytes[token.end], label));
    }
    let anchors = anchors
        .iter()
        .map(|&(byte, label)| {
            let at = normalized(byte);
            let source = aligned.source_tokens[..sources]
                .iter()
                .position(|token| token.begin >= at)
                .unwrap_or(sources);
            let before = origin
                .iter()
                .position(|&from| from >= source)
                .unwrap_or(tokens.len());
            (before, label)
        })
        .collect();
    Some(Projection {
        text: aligned.target_text,
        tokens,
        anchors,
    })
}

/// [`project`] through a direct model or a pivot.
fn project_translation(translation: &Translation, job: &AlignedJob) -> Option<Projection> {
    match translation {
        Translation::Direct(engine) => project(engine, &job.text, &job.labels, &job.anchors),
        Translation::Pivot { first, second, .. } => {
            let middle = project(first, &job.text, &job.labels, &job.anchors)?;
            let labels: Vec<(usize, usize)> = middle
                .tokens
                .iter()
                .map(|(range, label)| (range.start, *label))
                .collect();
            let anchors: Vec<(usize, usize)> = middle
                .anchors
                .iter()
                .map(|&(before, label)| {
                    let byte = middle
                        .tokens
                        .get(before)
                        .map_or(middle.text.len(), |(range, _)| range.start);
                    (byte, label)
                })
                .collect();
            project(second, &middle.text, &labels, &anchors)
        }
    }
}

/// A piece of output: text or HTML, inside a stack of inline elements.
struct Item {
    html: String,
    text: bool,
    stack: Vec<usize>,
}

/// The element path from the outermost to `id`.
fn path(elements: &[Element], id: usize) -> Vec<usize> {
    let mut path = vec![id];
    let mut at = id;
    while let Some(parent) = elements[at].parent {
        path.push(parent);
        at = parent;
    }
    path.reverse();
    path
}

/// Give each slot (its source piece) the elements around it in the
/// translation. A slot keeps the elements of its source piece, so no element
/// is lost; an element then also covers the slots between its first and last
/// that are plain text of its parent, so that it comes out once where the
/// words it covered stay together. Where the translation scattered them
/// among a sibling's, it comes out in parts.
fn stacks(prepared: &Prepared, slot_pieces: &[usize]) -> Vec<Vec<usize>> {
    let mut stacks: Vec<Vec<usize>> = slot_pieces
        .iter()
        .map(|&piece| prepared.pieces[piece].stack.clone())
        .collect();
    for (id, element) in prepared.elements.iter().enumerate() {
        let inside: Vec<usize> = (0..stacks.len())
            .filter(|&slot| stacks[slot].contains(&id))
            .collect();
        let (Some(&first), Some(&last)) = (inside.first(), inside.last()) else {
            continue;
        };
        let parent = element
            .parent
            .map(|parent| path(&prepared.elements, parent))
            .unwrap_or_default();
        let fillable =
            (first..=last).all(|slot| stacks[slot].contains(&id) || stacks[slot] == parent);
        if fillable {
            let own = path(&prepared.elements, id);
            for stack in &mut stacks[first..=last] {
                if !stack.contains(&id) {
                    *stack = own.clone();
                }
            }
        }
    }
    stacks
}

/// The words of a translation, each a token range and its label: tokens a
/// word is cut into ("L", "ingo", "jet") make one word when most of them
/// come from an element kept whole (the brand goes back once, whole); other
/// tokens stay apart, each with its own label. Punctuation stands alone.
fn words(prepared: &Prepared, projection: &Projection) -> Vec<(Range<usize>, usize)> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut previous_end: Option<char> = None;
    for (index, (range, _)) in projection.tokens.iter().enumerate() {
        let text = &projection.text[range.clone()];
        let first = text.chars().next();
        let continues = match (previous_end, first) {
            (Some(end), Some(first)) => end.is_alphanumeric() && first.is_alphanumeric(),
            // An empty token (a later byte of a char) stays with its word.
            (_, None) => !groups.is_empty(),
            _ => false,
        };
        match groups.last_mut() {
            Some(group) if continues => group.end = index + 1,
            _ => groups.push(index..index + 1),
        }
        if let Some(last) = text.chars().last() {
            previous_end = Some(last);
        }
    }
    groups
        .into_iter()
        .flat_map(|group| {
            let mut counts: Vec<(usize, usize)> = Vec::new();
            for (_, label) in &projection.tokens[group.clone()] {
                match counts.iter_mut().find(|(seen, _)| seen == label) {
                    Some((_, count)) => *count += 1,
                    None => counts.push((*label, 1)),
                }
            }
            let best = counts.iter().map(|(_, count)| *count).max().unwrap_or(0);
            let label = counts
                .iter()
                .find(|(_, count)| *count == best)
                .map_or(projection.tokens[group.start].1, |(label, _)| *label);
            if prepared.pieces[label].atomic.is_some() {
                vec![(group, label)]
            } else {
                group
                    .map(|token| (token..token + 1, projection.tokens[token].1))
                    .collect()
            }
        })
        .collect()
}

/// The output of one sentence translated with its alignment.
fn aligned_items(prepared: &Prepared, projection: &Projection) -> Vec<Item> {
    let words = words(prepared, projection);
    let atomic = |piece: usize| prepared.pieces[piece].atomic.is_some();
    // An element read aloud goes where its words went; the anchors place the
    // others, and those whose words the translation lost.
    let worded: HashSet<usize> = words
        .iter()
        .map(|(_, label)| *label)
        .filter(|&label| atomic(label))
        .collect();
    let mut anchors: Vec<(usize, usize)> = projection
        .anchors
        .iter()
        .copied()
        .filter(|(_, piece)| !worded.contains(piece))
        .collect();
    anchors.sort_by_key(|&(before, _)| before);

    // (html, is text, source piece)
    let mut slots: Vec<(String, bool, usize)> = Vec::new();
    let mut placed: HashSet<usize> = HashSet::new();
    let mut next_anchor = 0;
    // An element without text keeps the spaces it had around it.
    let mut space_after = false;
    let mut place = |piece: usize,
                     space: bool,
                     slots: &mut Vec<(String, bool, usize)>,
                     space_after: &mut bool| {
        if !placed.insert(piece) {
            return;
        }
        let range = &prepared.pieces[piece].range;
        let ends_blank = slots
            .last()
            .is_none_or(|(html, _, _)| html.ends_with(char::is_whitespace));
        let before =
            range.is_empty() && range.start > 0 && prepared.plain[..range.start].ends_with(' ');
        if (space || before) && !ends_blank {
            slots.push((" ".to_string(), true, piece));
        }
        let html = prepared.pieces[piece].atomic.clone().unwrap_or_default();
        slots.push((html, false, piece));
        *space_after = range.is_empty() && prepared.plain[range.start..].starts_with(' ');
    };
    for (group, label) in &words {
        while next_anchor < anchors.len() && anchors[next_anchor].0 <= group.start {
            place(anchors[next_anchor].1, false, &mut slots, &mut space_after);
            next_anchor += 1;
        }
        let start = projection.tokens[group.start].0.start;
        let end = projection.tokens[group.end - 1].0.end;
        let word = &projection.text[start..end];
        if atomic(*label) {
            let space = word.starts_with(char::is_whitespace);
            place(*label, space, &mut slots, &mut space_after);
        } else {
            if std::mem::take(&mut space_after) && !word.starts_with(char::is_whitespace) {
                slots.push((" ".to_string(), true, *label));
            }
            slots.push((escape_text(word), true, *label));
        }
    }
    for &(_, piece) in &anchors[next_anchor..] {
        place(piece, false, &mut slots, &mut space_after);
    }
    let pieces: Vec<usize> = slots.iter().map(|slot| slot.2).collect();
    let stacks = stacks(prepared, &pieces);
    slots
        .into_iter()
        .zip(stacks)
        .map(|((html, text, _), stack)| Item { html, text, stack })
        .collect()
}

/// The output of a sentence too long for the aligned path: each stretch of
/// text translated on its own.
fn piecewise_items(
    translation: &Translation,
    prepared: &Prepared,
    sentence: &Sentence,
) -> Vec<Item> {
    let mut items = Vec::new();
    for index in entries(prepared, sentence) {
        let piece = &prepared.pieces[index];
        let html = match &piece.atomic {
            Some(html) => html.clone(),
            None => {
                let start = piece.range.start.max(sentence.range.start);
                let end = piece.range.end.min(sentence.range.end);
                let text = &prepared.plain[start..end];
                let translated = translation
                    .translate_texts(&[text.trim()])
                    .pop()
                    .unwrap_or_default();
                let lead = if text.starts_with(' ') { " " } else { "" };
                let trail = if text.ends_with(' ') { " " } else { "" };
                escape_text(&format!("{lead}{translated}{trail}"))
            }
        };
        items.push(Item {
            html,
            text: piece.atomic.is_none(),
            stack: piece.stack.clone(),
        });
    }
    items
}

/// The pieces of a sentence in order, each once.
fn entries(prepared: &Prepared, sentence: &Sentence) -> Vec<usize> {
    let mut entries: Vec<(usize, usize)> = sentence
        .pieces
        .iter()
        .map(|&piece| (prepared.pieces[piece].range.start, piece))
        .chain(
            sentence
                .anchors
                .iter()
                .map(|&(offset, piece)| (sentence.range.start + offset, piece)),
        )
        .collect();
    entries.sort();
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .map(|(_, piece)| piece)
        .filter(|piece| seen.insert(*piece))
        .collect()
}

/// The output of a sentence with nothing to translate.
fn kept_items(prepared: &Prepared, sentence: &Sentence) -> Vec<Item> {
    entries(prepared, sentence)
        .into_iter()
        .map(|index| {
            let piece = &prepared.pieces[index];
            let html = match &piece.atomic {
                Some(html) => html.clone(),
                None => {
                    let start = piece.range.start.max(sentence.range.start);
                    let end = piece.range.end.min(sentence.range.end);
                    escape_text(&prepared.plain[start..end])
                }
            };
            Item {
                html,
                text: piece.atomic.is_none(),
                stack: piece.stack.clone(),
            }
        })
        .collect()
}

fn open_tag(element: &Element, reopened: bool) -> String {
    let mut tag = format!("<{}", element.name);
    for (name, value) in &element.attributes {
        if reopened && name == "id" {
            continue;
        }
        tag.push_str(&format!(" {name}=\"{}\"", escape_attribute(value)));
    }
    tag.push('>');
    tag
}

/// Write the items, opening and closing the inline elements between them.
fn emit(prepared: &Prepared, items: &[Item]) -> String {
    let mut out = String::new();
    let mut open: Vec<usize> = Vec::new();
    let mut opened: HashSet<usize> = HashSet::new();
    for item in items {
        let common = open
            .iter()
            .zip(&item.stack)
            .take_while(|(a, b)| a == b)
            .count();
        while open.len() > common {
            let id = open.pop().unwrap_or_default();
            out.push_str(&format!("</{}>", prepared.elements[id].name));
        }
        let mut html = item.html.as_str();
        if item.stack.len() > common && item.text {
            // A space before the first word of an element goes outside it.
            let kept = html.trim_start_matches(' ');
            out.push_str(&html[..html.len() - kept.len()]);
            html = kept;
        }
        for &id in &item.stack[common..] {
            out.push_str(&open_tag(&prepared.elements[id], !opened.insert(id)));
            open.push(id);
        }
        out.push_str(html);
    }
    while let Some(id) = open.pop() {
        out.push_str(&format!("</{}>", prepared.elements[id].name));
    }
    out
}

/// Translate HTML fragments (the [`Page::units`] of pages), keeping their
/// inline markup. Sentences in a single stretch of text go through one batch
/// ([`Translation::translate_texts`]); those across several inline elements
/// through the alignment, spread over the CPU cores.
pub fn translate_fragments(translation: &Translation, fragments: &[&str]) -> Vec<String> {
    let mut plain_jobs: Vec<String> = Vec::new();
    let mut aligned_jobs: Vec<AlignedJob> = Vec::new();
    let prepared: Vec<Prepared> = fragments
        .iter()
        .map(|fragment| prepare(fragment, &mut plain_jobs, &mut aligned_jobs))
        .collect();

    let plain_sources: Vec<&str> = plain_jobs.iter().map(String::as_str).collect();
    let plain_done = translation.translate_texts(&plain_sources);

    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .min(aligned_jobs.len().max(1));
    let chunk = aligned_jobs.len().div_ceil(workers).max(1);
    // One worker (a single core, or WebAssembly without threads): no thread.
    let aligned_done: Vec<Option<Projection>> = if workers <= 1 {
        aligned_jobs
            .iter()
            .map(|job| project_translation(translation, job))
            .collect()
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = aligned_jobs
                .chunks(chunk)
                .map(|jobs| {
                    scope.spawn(move || {
                        jobs.iter()
                            .map(|job| project_translation(translation, job))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        })
    };

    prepared
        .iter()
        .map(|prepared| {
            let mut items: Vec<Item> = Vec::new();
            let mut previous_end: Option<usize> = None;
            for sentence in &prepared.sentences {
                let sentence_items = match sentence.job {
                    Job::Keep => kept_items(prepared, sentence),
                    Job::Plain(index) => {
                        let piece = &prepared.pieces[sentence.pieces[0]];
                        vec![Item {
                            html: escape_text(&plain_done[index]),
                            text: true,
                            stack: piece.stack.clone(),
                        }]
                    }
                    Job::Aligned(index) => match &aligned_done[index] {
                        Some(projection) => aligned_items(prepared, projection),
                        None => piecewise_items(translation, prepared, sentence),
                    },
                };
                if let Some(end) = previous_end {
                    let gap = &prepared.plain[end..sentence.range.start];
                    if !gap.is_empty() {
                        let before = items
                            .last()
                            .map(|item| item.stack.clone())
                            .unwrap_or_default();
                        let after = sentence_items
                            .first()
                            .map(|item| item.stack.clone())
                            .unwrap_or_default();
                        let common = before
                            .iter()
                            .zip(&after)
                            .take_while(|(a, b)| a == b)
                            .count();
                        items.push(Item {
                            html: escape_text(gap),
                            text: true,
                            stack: before[..common].to_vec(),
                        });
                    }
                }
                previous_end = Some(sentence.range.end);
                items.extend(sentence_items);
            }
            let body = emit(prepared, &items);
            let lead = if prepared.lead { " " } else { "" };
            let trail = if prepared.trail { " " } else { "" };
            format!("{lead}{body}{trail}")
        })
        .collect()
}
