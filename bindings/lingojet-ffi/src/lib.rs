//! Lingojet for Swift (iOS, macOS) and Kotlin (Android), through UniFFI.
//!
//! A [`Translator`] translates one language pair, on the device: it downloads
//! its models once (verified, kept in a folder the app chooses), or loads
//! files the app ships. Every call blocks while it works: call it off the main
//! thread (a Swift `Task.detached`, a Kotlin `Dispatchers.Default`).

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use lingojet::cache::Cache;
use lingojet::engine::{Engine, Translation};
use lingojet::fetch::NetworkFetch;

uniffi::setup_scaffolding!();

/// What went wrong: a model that could not be downloaded or loaded, a
/// language pair no model covers, a folder that could not be written. The
/// message says which (`localizedDescription` in Swift, `message` in Kotlin).
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum LingojetError {
    Failed(String),
}

impl fmt::Display for LingojetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LingojetError::Failed(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for LingojetError {}

impl From<String> for LingojetError {
    fn from(message: String) -> LingojetError {
        LingojetError::Failed(message)
    }
}

/// `threads` CPU cores for every engine of a translation (0: all of them).
fn with_threads(translation: Translation, threads: u32) -> Translation {
    let threads = threads as usize;
    match translation {
        Translation::Direct(engine) => Translation::Direct(engine.with_threads(threads)),
        Translation::Pivot {
            pivot,
            first,
            second,
        } => Translation::Pivot {
            pivot,
            first: first.with_threads(threads),
            second: second.with_threads(threads),
        },
    }
}

/// Translates one language pair, on the device.
#[derive(uniffi::Object)]
pub struct Translator {
    translation: Translation,
    from: String,
    to: String,
}

#[uniffi::export]
impl Translator {
    /// The translator for `from` → `to` (language codes: "en", "fr", "de"...),
    /// its models downloaded into `cache_dir` the first time, then read from
    /// there, also with no network. A pair without English (fr → de) goes
    /// through English, with two models. `threads`: CPU cores to use, 0 for all.
    #[uniffi::constructor]
    pub fn download(
        from: String,
        to: String,
        cache_dir: String,
        threads: u32,
    ) -> Result<Arc<Translator>, LingojetError> {
        let cache = Cache::with_root(&cache_dir);
        let translation =
            lingojet::loader::load_translation(&NetworkFetch::new(), &cache, &from, &to)?;
        Ok(Arc::new(Translator {
            translation: with_threads(translation, threads),
            from,
            to,
        }))
    }

    /// The translator for a model the app ships: the model file and the
    /// vocabularies of the source and target languages (often the same file).
    #[uniffi::constructor]
    pub fn from_files(
        from: String,
        to: String,
        model: String,
        source_vocabulary: String,
        target_vocabulary: String,
        threads: u32,
    ) -> Result<Arc<Translator>, LingojetError> {
        let engine = Engine::load(&model, &source_vocabulary, &target_vocabulary)?;
        let translation = with_threads(Translation::Direct(engine), threads);
        Ok(Arc::new(Translator {
            translation,
            from,
            to,
        }))
    }

    /// `text` translated: any length, sentence by sentence.
    pub fn translate(&self, text: String) -> String {
        self.translation.translate_long(&text)
    }

    /// Several texts translated together, in the same order: faster than one
    /// by one (the sentences of all of them share the work).
    pub fn translate_texts(&self, texts: Vec<String>) -> Vec<String> {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        self.translation.translate_texts(&texts)
    }

    /// HTML translated, its tags, links and attributes kept in place: a whole
    /// page comes back a page (its `lang` set), a fragment a fragment.
    pub fn translate_html(&self, html: String) -> Result<String, LingojetError> {
        Ok(lingojet::html::translate_html(
            &self.translation,
            &html,
            &self.to,
        )?)
    }

    /// The language translated from.
    pub fn source_language(&self) -> String {
        self.from.clone()
    }

    /// The language translated into.
    pub fn target_language(&self) -> String {
        self.to.clone()
    }

    /// The language a pair without English goes through ("en"), if it does.
    pub fn pivot(&self) -> Option<String> {
        self.translation.pivot().map(str::to_string)
    }
}

/// The language pairs downloaded into `cache_dir`, as "en-fr", with their size.
#[derive(uniffi::Record)]
pub struct CachedModel {
    pub name: String,
    pub bytes: u64,
}

/// The models downloaded into `cache_dir`.
#[uniffi::export]
pub fn cached_models(cache_dir: String) -> Result<Vec<CachedModel>, LingojetError> {
    if !Path::new(&cache_dir).exists() {
        return Ok(Vec::new());
    }
    let pairs = Cache::with_root(&cache_dir).list_cached()?;
    Ok(pairs
        .into_iter()
        .map(|pair| CachedModel {
            name: pair.name,
            bytes: pair.bytes,
        })
        .collect())
}

/// Delete one downloaded model ("en-fr") from `cache_dir`: true if it was there.
#[uniffi::export]
pub fn remove_model(cache_dir: String, name: String) -> Result<bool, LingojetError> {
    Ok(Cache::with_root(&cache_dir).remove_pair(&name)?)
}

/// The CPU kernel translations run on ("i8mm+neon64", "dotprod", "scalar"...).
#[uniffi::export]
pub fn lingojet_kernel() -> String {
    lingojet::gemm::backend().to_string()
}

/// The version of Lingojet.
#[uniffi::export]
pub fn lingojet_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
