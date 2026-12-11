//! Preservation of LightFrame inline markup (`<1>…</1>`, `<br/>`) during translation.
//!
//! Mirrors `src/lib/content-i18n/marks.ts` in LightFrame:
//! - `<n>…</n>` maps to `<span data-lf="n">…</span>` for `lingojet::html::translate_fragments`,
//! - `<br/>` maps to `<br>`,
//! - output is converted back and validated to contain the exact same set of open/close
//!   marker tokens as the input; if alignment ever drops a marker, we fall back to
//!   translating each text run between markers independently so markup is never broken.

use lingojet::engine::Translation;

/// Convert LightFrame marked text to an HTML fragment suitable for `lingojet::html`.
pub fn marked_to_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 32);
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some((end, replacement)) = parse_marker(input, i) {
                out.push_str(&replacement);
                i = end;
                continue;
            }
            out.push_str("&lt;");
            i += 1;
        } else if bytes[i] == b'>' {
            out.push_str("&gt;");
            i += 1;
        } else if bytes[i] == b'&' {
            out.push_str("&amp;");
            i += 1;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Parse a LightFrame marker starting at `start` (`<1>`, `</1>`, `<br/>`, `<br />`).
fn parse_marker(input: &str, start: usize) -> Option<(usize, String)> {
    let rest = &input[start..];
    let close = rest.find('>')?;
    let inner = &rest[1..close];
    let next = start + close + 1;
    if inner.eq_ignore_ascii_case("br/")
        || inner.eq_ignore_ascii_case("br /")
        || inner.eq_ignore_ascii_case("br")
    {
        return Some((next, "<br>".to_string()));
    }
    if let Some(num) = inner.strip_prefix('/') {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return Some((next, "</span>".to_string()));
        }
    } else if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
        return Some((next, format!("<span data-lf=\"{inner}\">")));
    }
    None
}

/// Convert a translated HTML fragment back into LightFrame marked text.
pub fn html_to_marked(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = html[i..].find('>') {
                let tag = &html[i + 1..i + rel_end];
                let lower = tag.trim().to_ascii_lowercase();
                if lower == "br" || lower == "br/" || lower == "br /" {
                    out.push_str("<br/>");
                } else if lower.starts_with("span") {
                    if let Some(id) = extract_lf_id(tag) {
                        out.push('<');
                        out.push_str(&id);
                        out.push('>');
                        stack.push(id);
                    }
                } else if lower == "/span" {
                    if let Some(id) = stack.pop() {
                        out.push_str("</");
                        out.push_str(&id);
                        out.push('>');
                    }
                }
                i += rel_end + 1;
                continue;
            }
        }
        if bytes[i] == b'&' {
            if html[i..].starts_with("&amp;") {
                out.push('&');
                i += 5;
                continue;
            } else if html[i..].starts_with("&lt;") {
                out.push('<');
                i += 4;
                continue;
            } else if html[i..].starts_with("&gt;") {
                out.push('>');
                i += 4;
                continue;
            } else if html[i..].starts_with("&quot;") {
                out.push('"');
                i += 6;
                continue;
            } else if html[i..].starts_with("&#39;") || html[i..].starts_with("&apos;") {
                let len = if html[i..].starts_with("&#39;") { 5 } else { 6 };
                out.push('\'');
                i += len;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    while let Some(id) = stack.pop() {
        out.push_str("</");
        out.push_str(&id);
        out.push('>');
    }
    out
}

fn extract_lf_id(tag: &str) -> Option<String> {
    let needle = "data-lf=";
    let pos = tag.to_ascii_lowercase().find(needle)?;
    let after = &tag[pos + needle.len()..];
    let trimmed = after.trim_start();
    let digits = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else if let Some(rest) = trimmed.strip_prefix('\'') {
        rest.split('\'').next()?
    } else {
        trimmed.split_whitespace().next()?
    };
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(digits.to_string())
    } else {
        None
    }
}

/// Extract the multiset of LightFrame markers (`<1>`, `</1>`, `<br/>`) in sorted order.
fn marker_signature(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel) = text[i..].find('>') {
                let inner = &text[i + 1..i + rel];
                if inner.eq_ignore_ascii_case("br/")
                    || inner.eq_ignore_ascii_case("br /")
                    || inner.eq_ignore_ascii_case("br")
                {
                    tokens.push("<br/>".to_string());
                    i += rel + 1;
                    continue;
                }
                if let Some(num) = inner.strip_prefix('/') {
                    if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                        tokens.push(format!("</{num}>"));
                        i += rel + 1;
                        continue;
                    }
                } else if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
                    tokens.push(format!("<{num}>", num = inner));
                    i += rel + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    tokens.sort();
    tokens
}

pub fn has_markers(text: &str) -> bool {
    !marker_signature(text).is_empty()
}

/// Check that `candidate` keeps the exact same LightFrame markers and balanced nesting as `source`.
pub fn is_valid_marked(source: &str, candidate: &str) -> bool {
    if marker_signature(source) != marker_signature(candidate) {
        return false;
    }
    // Verify well-nested `<n>...</n>` tags.
    let mut stack: Vec<&str> = Vec::new();
    let mut i = 0;
    let bytes = candidate.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel) = candidate[i..].find('>') {
                let inner = &candidate[i + 1..i + rel];
                if let Some(num) = inner.strip_prefix('/') {
                    if !num.is_empty()
                        && num.bytes().all(|b| b.is_ascii_digit())
                        && stack.pop() != Some(num)
                    {
                        return false;
                    }
                } else if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
                    stack.push(inner);
                }
                i += rel + 1;
                continue;
            }
        }
        i += 1;
    }
    stack.is_empty()
}

/// Translate a marked string piece-by-piece, preserving every marker token verbatim.
fn translate_piecewise(translation: &Translation, input: &str) -> String {
    let mut parts: Vec<(bool, &str)> = Vec::new();
    let mut last = 0;
    let mut i = 0;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some((end, _)) = parse_marker(input, i) {
                if i > last {
                    parts.push((false, &input[last..i]));
                }
                parts.push((true, &input[i..end]));
                i = end;
                last = end;
                continue;
            }
        }
        i += 1;
    }
    if last < input.len() {
        parts.push((false, &input[last..]));
    }

    let text_runs: Vec<&str> = parts
        .iter()
        .filter(|(is_tag, s)| !*is_tag && !s.trim().is_empty())
        .map(|(_, s)| s.trim())
        .collect();
    if text_runs.is_empty() {
        return input.to_string();
    }
    let translated = translation.translate_texts(&text_runs);
    let mut tr_iter = translated.into_iter();
    let mut out = String::with_capacity(input.len() + 32);
    for (is_tag, piece) in parts {
        if is_tag || piece.trim().is_empty() {
            out.push_str(piece);
        } else {
            let lead = piece.len() - piece.trim_start().len();
            let trail = piece.len() - piece.trim_end().len();
            out.push_str(&piece[..lead]);
            out.push_str(&tr_iter.next().unwrap_or_else(|| piece.trim().to_string()));
            out.push_str(&piece[piece.len() - trail..]);
        }
    }
    out
}

/// Translate a batch of LightFrame marked strings, keeping `<n>…</n>` and `<br/>` intact.
pub fn translate_marked_batch(translation: &Translation, inputs: &[&str]) -> Vec<String> {
    let html_inputs: Vec<String> = inputs.iter().map(|s| marked_to_html(s)).collect();
    let html_refs: Vec<&str> = html_inputs.iter().map(String::as_str).collect();
    let translated_html = lingojet::html::translate_fragments(translation, &html_refs);
    inputs
        .iter()
        .zip(translated_html.iter())
        .map(|(src, out_html)| {
            let candidate = html_to_marked(out_html);
            if is_valid_marked(src, &candidate) {
                candidate
            } else {
                translate_piecewise(translation, src)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_markers_and_entities() {
        let src = "Click <1>here & now</1><br/>for <2>more</2>";
        let html = marked_to_html(src);
        assert_eq!(
            html,
            "Click <span data-lf=\"1\">here &amp; now</span><br>for <span data-lf=\"2\">more</span>"
        );
        let back = html_to_marked(&html);
        assert_eq!(back, src);
        assert!(is_valid_marked(src, &back));
    }

    #[test]
    fn rejects_dropped_or_mismatched_markers() {
        assert!(!is_valid_marked("Hello <1>world</1>", "Hello world"));
        assert!(!is_valid_marked("<1>a</1> <2>b</2>", "<1>a <2>b</1></2>"));
        assert!(is_valid_marked("<1>a</1> <2>b</2>", "<2>b</2> <1>a</1>"));
    }
}
