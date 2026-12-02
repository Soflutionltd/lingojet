//! Lingojet for Python (PyO3): the `lingojet` package. Translation releases
//! the GIL, so several Python threads translate at once.

use std::path::PathBuf;

use lingojet::cache::Cache;
use lingojet::engine::{Engine, Translation};
use lingojet::fetch::NetworkFetch;
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

create_exception!(
    _lingojet,
    LingojetError,
    PyException,
    "A model that could not be downloaded or loaded, a pair no model covers."
);

fn failed(message: String) -> PyErr {
    LingojetError::new_err(message)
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
#[pyclass(frozen, module = "lingojet")]
struct Translator {
    translation: Translation,
    source: String,
    target: String,
}

#[pymethods]
impl Translator {
    /// The translator for source -> target, its models downloaded into
    /// cache_dir (default: the user cache folder) the first time.
    #[staticmethod]
    #[pyo3(signature = (source, target, cache_dir=None, threads=0))]
    fn download(
        py: Python<'_>,
        source: String,
        target: String,
        cache_dir: Option<String>,
        threads: usize,
    ) -> PyResult<Translator> {
        let cache = cache(cache_dir);
        let translation = py
            .detach(|| {
                lingojet::loader::load_translation(&NetworkFetch::new(), &cache, &source, &target)
            })
            .map_err(failed)?;
        Ok(Translator {
            translation: with_threads(translation, threads),
            source,
            target,
        })
    }

    /// The translator for model files at hand.
    #[staticmethod]
    #[pyo3(signature = (source, target, model, source_vocabulary, target_vocabulary, threads=0))]
    fn from_files(
        py: Python<'_>,
        source: String,
        target: String,
        model: String,
        source_vocabulary: String,
        target_vocabulary: String,
        threads: usize,
    ) -> PyResult<Translator> {
        let engine = py
            .detach(|| Engine::load(&model, &source_vocabulary, &target_vocabulary))
            .map_err(failed)?;
        Ok(Translator {
            translation: with_threads(Translation::Direct(engine), threads),
            source,
            target,
        })
    }

    #[getter]
    fn source_language(&self) -> String {
        self.source.clone()
    }

    #[getter]
    fn target_language(&self) -> String {
        self.target.clone()
    }

    /// The language a pair without English goes through, if it does.
    #[getter]
    fn pivot(&self) -> Option<String> {
        self.translation.pivot().map(str::to_string)
    }

    /// text translated, any length, sentence by sentence.
    fn translate(&self, py: Python<'_>, text: String) -> String {
        py.detach(|| self.translation.translate_long(&text))
    }

    /// Several texts translated together, in the same order.
    fn translate_texts(&self, py: Python<'_>, texts: Vec<String>) -> Vec<String> {
        py.detach(|| {
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            self.translation.translate_texts(&texts)
        })
    }

    /// HTML translated, tags kept: a page stays a page, a fragment a fragment.
    fn translate_html(&self, py: Python<'_>, html: String) -> PyResult<String> {
        py.detach(|| lingojet::html::translate_html(&self.translation, &html, &self.target))
            .map_err(failed)
    }

    fn __repr__(&self) -> String {
        format!("Translator({:?} -> {:?})", self.source, self.target)
    }
}

/// The downloaded models, as (name, bytes).
#[pyfunction]
#[pyo3(signature = (cache_dir=None))]
fn cached_models(cache_dir: Option<String>) -> PyResult<Vec<(String, u64)>> {
    let cache = cache(cache_dir);
    if !cache.root().exists() {
        return Ok(Vec::new());
    }
    Ok(cache
        .list_cached()
        .map_err(failed)?
        .into_iter()
        .map(|pair| (pair.name, pair.bytes))
        .collect())
}

/// Delete a downloaded model ("en-fr"): True if it was there.
#[pyfunction]
#[pyo3(signature = (name, cache_dir=None))]
fn remove_model(name: String, cache_dir: Option<String>) -> PyResult<bool> {
    cache(cache_dir).remove_pair(&name).map_err(failed)
}

/// The CPU kernel translations run on.
#[pyfunction]
fn kernel() -> &'static str {
    lingojet::gemm::backend()
}

#[pymodule]
fn _lingojet(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Translator>()?;
    module.add_function(wrap_pyfunction!(cached_models, module)?)?;
    module.add_function(wrap_pyfunction!(remove_model, module)?)?;
    module.add_function(wrap_pyfunction!(kernel, module)?)?;
    module.add("LingojetError", module.py().get_type::<LingojetError>())?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
