//! The JavaScript interface (feature `wasm`), through wasm-bindgen: what the
//! npm package (`packages/lingojet`) runs in a Web Worker.
//!
//! - [`Translator`] translates text and HTML fragments, through one model or
//!   two chained by a pivot ([`Translator::pivot`]).
//! - [`model_plan`] reads Mozilla's model list (the Remote Settings records)
//!   and says which files a language pair needs, with their addresses and
//!   checksums; [`decompress`] unpacks and checks a downloaded file. The
//!   downloading and the caching are the JavaScript side's.

use wasm_bindgen::prelude::*;

use crate::engine::{Engine, Translation};

/// A loaded translation, one language direction.
#[wasm_bindgen]
pub struct Translator {
    translation: Translation,
}

#[wasm_bindgen]
impl Translator {
    /// Load a model from its bytes: the model and the source and target
    /// vocabularies (the same file for most pairs).
    #[wasm_bindgen(constructor)]
    pub fn new(model: &[u8], src_vocab: &[u8], trg_vocab: &[u8]) -> Result<Translator, JsError> {
        let engine = Engine::from_bytes(model, src_vocab, trg_vocab)
            .map_err(|error| JsError::new(&error))?;
        Ok(Translator {
            translation: Translation::Direct(engine),
        })
    }

    /// Chain two direct translations through `pivot` (French to Russian as
    /// French to English, then English to Russian). Both are used up.
    pub fn pivot(
        first: Translator,
        second: Translator,
        pivot: String,
    ) -> Result<Translator, JsError> {
        match (first.translation, second.translation) {
            (Translation::Direct(first), Translation::Direct(second)) => Ok(Translator {
                translation: Translation::Pivot {
                    pivot,
                    first,
                    second,
                },
            }),
            _ => Err(JsError::new("a pivot chains two direct translations")),
        }
    }

    /// Translate a text of any length.
    pub fn translate(&self, text: &str) -> String {
        self.translation
            .translate_texts(&[text])
            .pop()
            .unwrap_or_default()
    }

    /// Translate several texts, their sentences together.
    #[wasm_bindgen(js_name = translateTexts)]
    pub fn translate_texts(&self, texts: Vec<String>) -> Vec<String> {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        self.translation.translate_texts(&texts)
    }

    /// Translate HTML fragments (text and inline elements: links, bold,
    /// code...), keeping their markup; see `src/html.rs`.
    #[wasm_bindgen(js_name = translateHtml)]
    pub fn translate_html(&self, fragments: Vec<String>) -> Vec<String> {
        let fragments: Vec<&str> = fragments.iter().map(String::as_str).collect();
        crate::html::translate_fragments(&self.translation, &fragments)
    }
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The files of one model, as JSON: `{"url": ..., "sha256": ..., "name": ...}`.
fn file_json(record: &crate::remote::Record) -> String {
    format!(
        "{{\"url\":{},\"sha256\":{},\"name\":{}}}",
        json_string(&record.cdn_url()),
        record
            .decompressed_hash
            .as_deref()
            .map_or("null".to_string(), json_string),
        json_string(&record.name)
    )
}

fn leg_json(records: &[crate::remote::Record], src: &str, trg: &str) -> Result<String, String> {
    use crate::remote::pick;
    let model =
        pick(records, "model", src, trg).ok_or_else(|| format!("no model for {src}-{trg}"))?;
    let (src_vocab, trg_vocab) = match pick(records, "vocab", src, trg) {
        Some(vocab) => (vocab, vocab),
        None => (
            pick(records, "srcvocab", src, trg)
                .ok_or_else(|| format!("no vocabulary for {src}-{trg}"))?,
            pick(records, "trgvocab", src, trg)
                .ok_or_else(|| format!("no vocabulary for {src}-{trg}"))?,
        ),
    };
    Ok(format!(
        "{{\"src\":{},\"trg\":{},\"model\":{},\"srcVocab\":{},\"trgVocab\":{}}}",
        json_string(src),
        json_string(trg),
        file_json(model),
        file_json(src_vocab),
        file_json(trg_vocab)
    ))
}

/// The files `src` to `trg` needs, from the Remote Settings records JSON
/// (`remoteRecordsUrl()`), as JSON: `{"pivot": null | "en", "legs": [{"src",
/// "trg", "model", "srcVocab", "trgVocab"}]}`, each file `{"url", "sha256",
/// "name"}`; two legs, in order, for a pivot.
#[wasm_bindgen(js_name = modelPlan)]
pub fn model_plan(records_json: &str, src: &str, trg: &str) -> Result<String, JsError> {
    let plan = || -> Result<String, String> {
        let records = crate::remote::parse_records(records_json)?;
        match crate::route::resolve_route(&records, src, trg)? {
            crate::route::Route::Direct { src, trg } => Ok(format!(
                "{{\"pivot\":null,\"legs\":[{}]}}",
                leg_json(&records, &src, &trg)?
            )),
            crate::route::Route::Pivot { src, pivot, trg } => Ok(format!(
                "{{\"pivot\":{},\"legs\":[{},{}]}}",
                json_string(&pivot),
                leg_json(&records, &src, &pivot)?,
                leg_json(&records, &pivot, &trg)?
            )),
        }
    };
    plan().map_err(|error| JsError::new(&error))
}

/// The HTML rules of `src/html.rs`, as JSON, for a page translated in place
/// by JavaScript: `{"skipped", "atomic", "readAloud", "inline",
/// "textAttributes", "rightToLeft"}`, each a list of names.
#[wasm_bindgen(js_name = htmlRules)]
pub fn html_rules() -> String {
    let list = |names: &[&str]| {
        let quoted: Vec<String> = names.iter().map(|name| json_string(name)).collect();
        format!("[{}]", quoted.join(","))
    };
    use crate::html::{ATOMIC, INLINE, READ_ALOUD, RIGHT_TO_LEFT, SKIPPED, TEXT_ATTRIBUTES};
    format!(
        "{{\"skipped\":{},\"atomic\":{},\"readAloud\":{},\"inline\":{},\"textAttributes\":{},\"rightToLeft\":{}}}",
        list(SKIPPED),
        list(ATOMIC),
        list(READ_ALOUD),
        list(INLINE),
        list(TEXT_ATTRIBUTES),
        list(RIGHT_TO_LEFT)
    )
}

/// The address of Mozilla's model list (Remote Settings records).
#[wasm_bindgen(js_name = remoteRecordsUrl)]
pub fn remote_records_url() -> String {
    crate::remote::records_url()
}

/// Unpack a downloaded model file (zstd) and check it against its SHA-256
/// (hex), when there is one.
#[wasm_bindgen]
pub fn decompress(compressed: &[u8], sha256: Option<String>) -> Result<Vec<u8>, JsError> {
    crate::cache::verify_and_decompress(compressed, sha256.as_deref())
        .map_err(|error| JsError::new(&error))
}

/// The CPU kernel translations run on ("wasm-simd128" or "scalar").
#[wasm_bindgen]
pub fn kernel() -> String {
    #[cfg(any(feature = "gemmology", fast_gemm))]
    {
        crate::gemm::backend().to_string()
    }
    #[cfg(not(any(feature = "gemmology", fast_gemm)))]
    {
        "scalar".to_string()
    }
}

/// The version of Lingojet.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
