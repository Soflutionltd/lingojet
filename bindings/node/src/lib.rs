//! Lingojet for Node.js (napi-rs), the `lingojet-native` package. Loading and
//! translating run on libuv's thread pool and return promises: Node's event
//! loop never waits.

use std::path::PathBuf;
use std::sync::Arc;

use lingojet::cache::Cache;
use lingojet::engine::{Engine, Translation};
use lingojet::fetch::NetworkFetch;
use napi::bindgen_prelude::AsyncTask;
use napi::{Env, Error, Result, Task};
use napi_derive::napi;

fn failed(message: String) -> Error {
    Error::from_reason(message)
}

fn cache(cache_dir: Option<String>) -> Cache {
    cache_dir.map_or_else(Cache::locate, |dir| Cache::with_root(PathBuf::from(dir)))
}

fn with_threads(translation: Translation, threads: usize) -> Translation {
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

/// Translates one language pair, on this machine.
#[napi]
pub struct Translator {
    translation: Arc<Translation>,
    source: String,
    target: String,
}

/// Where a translator's models come from.
pub enum Source {
    Download {
        cache_dir: Option<String>,
    },
    Files {
        model: String,
        source_vocabulary: String,
        target_vocabulary: String,
    },
}

pub struct Load {
    source: String,
    target: String,
    from: Source,
    threads: u32,
}

impl Task for Load {
    type Output = Translation;
    type JsValue = Translator;

    fn compute(&mut self) -> Result<Translation> {
        let translation = match &self.from {
            Source::Download { cache_dir } => lingojet::loader::load_translation(
                &NetworkFetch::new(),
                &cache(cache_dir.clone()),
                &self.source,
                &self.target,
            ),
            Source::Files {
                model,
                source_vocabulary,
                target_vocabulary,
            } => Engine::load(model, source_vocabulary, target_vocabulary).map(Translation::Direct),
        }
        .map_err(failed)?;
        Ok(with_threads(translation, self.threads as usize))
    }

    fn resolve(&mut self, _env: Env, translation: Translation) -> Result<Translator> {
        Ok(Translator {
            translation: Arc::new(translation),
            source: std::mem::take(&mut self.source),
            target: std::mem::take(&mut self.target),
        })
    }
}

/// One text (or HTML) translated, off the event loop.
pub struct TranslateText {
    translation: Arc<Translation>,
    target: String,
    text: String,
    html: bool,
}

impl Task for TranslateText {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<String> {
        if self.html {
            lingojet::html::translate_html(&self.translation, &self.text, &self.target)
                .map_err(failed)
        } else {
            Ok(self.translation.translate_long(&self.text))
        }
    }

    fn resolve(&mut self, _env: Env, output: String) -> Result<String> {
        Ok(output)
    }
}

/// Several texts translated together, off the event loop.
pub struct TranslateTexts {
    translation: Arc<Translation>,
    texts: Vec<String>,
}

impl Task for TranslateTexts {
    type Output = Vec<String>;
    type JsValue = Vec<String>;

    fn compute(&mut self) -> Result<Vec<String>> {
        let texts: Vec<&str> = self.texts.iter().map(String::as_str).collect();
        Ok(self.translation.translate_texts(&texts))
    }

    fn resolve(&mut self, _env: Env, output: Vec<String>) -> Result<Vec<String>> {
        Ok(output)
    }
}

#[napi]
impl Translator {
    /// The translator for source -> target ("en", "fr"...), its models
    /// downloaded into cacheDir (default: the user cache folder) the first
    /// time. A pair without English goes through English. threads: CPU cores,
    /// 0 (default) for all.
    #[napi(ts_return_type = "Promise<Translator>")]
    pub fn download(
        source: String,
        target: String,
        cache_dir: Option<String>,
        threads: Option<u32>,
    ) -> AsyncTask<Load> {
        AsyncTask::new(Load {
            source,
            target,
            from: Source::Download { cache_dir },
            threads: threads.unwrap_or(0),
        })
    }

    /// The translator for model files at hand.
    #[napi(ts_return_type = "Promise<Translator>")]
    pub fn from_files(
        source: String,
        target: String,
        model: String,
        source_vocabulary: String,
        target_vocabulary: String,
        threads: Option<u32>,
    ) -> AsyncTask<Load> {
        AsyncTask::new(Load {
            source,
            target,
            from: Source::Files {
                model,
                source_vocabulary,
                target_vocabulary,
            },
            threads: threads.unwrap_or(0),
        })
    }

    #[napi(getter)]
    pub fn source_language(&self) -> String {
        self.source.clone()
    }

    #[napi(getter)]
    pub fn target_language(&self) -> String {
        self.target.clone()
    }

    /// The language a pair without English goes through, if it does.
    #[napi(getter)]
    pub fn pivot(&self) -> Option<String> {
        self.translation.pivot().map(str::to_string)
    }

    fn text_job(&self, text: String, html: bool) -> AsyncTask<TranslateText> {
        AsyncTask::new(TranslateText {
            translation: Arc::clone(&self.translation),
            target: self.target.clone(),
            text,
            html,
        })
    }

    /// text translated, any length, sentence by sentence.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn translate(&self, text: String) -> AsyncTask<TranslateText> {
        self.text_job(text, false)
    }

    /// Several texts translated together, in the same order.
    #[napi(ts_return_type = "Promise<string[]>")]
    pub fn translate_texts(&self, texts: Vec<String>) -> AsyncTask<TranslateTexts> {
        AsyncTask::new(TranslateTexts {
            translation: Arc::clone(&self.translation),
            texts,
        })
    }

    /// HTML translated, tags kept: a page stays a page, a fragment a fragment.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn translate_html(&self, html: String) -> AsyncTask<TranslateText> {
        self.text_job(html, true)
    }
}

/// A downloaded model: its name ("en-fr") and size.
#[napi(object)]
pub struct CachedModel {
    pub name: String,
    pub bytes: f64,
}

/// The downloaded models.
#[napi]
pub fn cached_models(cache_dir: Option<String>) -> Result<Vec<CachedModel>> {
    let cache = cache(cache_dir);
    if !cache.root().exists() {
        return Ok(Vec::new());
    }
    Ok(cache
        .list_cached()
        .map_err(failed)?
        .into_iter()
        .map(|pair| CachedModel {
            name: pair.name,
            bytes: pair.bytes as f64,
        })
        .collect())
}

/// Delete a downloaded model ("en-fr"): true if it was there.
#[napi]
pub fn remove_model(name: String, cache_dir: Option<String>) -> Result<bool> {
    cache(cache_dir).remove_pair(&name).map_err(failed)
}

/// The CPU kernel translations run on ("i8mm+neon64", "avx2"...).
#[napi]
pub fn kernel() -> String {
    lingojet::gemm::backend().to_string()
}

/// The version of Lingojet.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
