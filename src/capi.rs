//! The C interface (feature `capi`): the engine for C, C++, Swift, Kotlin,
//! Python, Node, PHP and any language with a C FFI. The header is
//! `include/lingojet.h`, generated from this file by cbindgen
//! (`cbindgen --config cbindgen.toml --output include/lingojet.h src/capi.rs`).
//!
//! Strings are UTF-8 and NUL-terminated. A function that fails returns NULL
//! (or a negative number) and leaves a message for [`lingojet_last_error`], per
//! thread. Strings Lingojet returns are freed with [`lingojet_string_free`],
//! engines with [`lingojet_engine_free`]. One engine may be used from several
//! threads at once. A Rust panic never crosses into C: it becomes an error.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::engine::Engine;

/// A loaded translation model, one language direction. Opaque.
pub struct LingojetEngine {
    engine: Option<Engine>,
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_error(message: &str) {
    // A message with a NUL byte in it is cut there.
    let message = message.split('\0').next().unwrap_or_default();
    let message = CString::new(message).unwrap_or_default();
    LAST_ERROR.with(|slot| *slot.borrow_mut() = message);
}

/// Runs `body`, turning an error or a panic into `failed` and a message for
/// `lingojet_last_error`.
fn guard<T>(failed: T, body: impl FnOnce() -> Result<T, String>) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(value)) => value,
        Ok(Err(message)) => {
            set_error(&message);
            failed
        }
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_owned());
            set_error(&format!("internal error: {message}"));
            failed
        }
    }
}

/// `text` as a Rust string, or why not.
///
/// # Safety
/// `text` is null or points to a NUL-terminated string valid for the call.
unsafe fn utf8<'a>(text: *const c_char, what: &str) -> Result<&'a str, String> {
    if text.is_null() {
        return Err(format!("{what} is NULL"));
    }
    // SAFETY: non-null, and NUL-terminated by the caller's contract.
    unsafe { CStr::from_ptr(text) }
        .to_str()
        .map_err(|_| format!("{what} is not valid UTF-8"))
}

fn to_c(text: String) -> Result<*mut c_char, String> {
    CString::new(text)
        .map(CString::into_raw)
        .map_err(|_| "the translation contains a NUL byte".to_owned())
}

/// The engine behind `engine`, or why not.
///
/// # Safety
/// `engine` is null or a live pointer from `lingojet_engine_load*`.
unsafe fn engine_of<'a>(engine: *const LingojetEngine) -> Result<&'a Engine, String> {
    // SAFETY: null or live, by the caller's contract.
    unsafe { engine.as_ref() }
        .and_then(|handle| handle.engine.as_ref())
        .ok_or_else(|| "the engine is NULL".to_owned())
}

/// Load a model from its files: the model (`model.*.intgemm*.bin`) and the
/// source and target vocabularies (`*.spm`, the same file for most pairs).
/// The model is memory-mapped where the platform allows it. Returns NULL on
/// failure (see `lingojet_last_error`).
///
/// # Safety
/// Each path is NULL or a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn lingojet_engine_load(
    model_path: *const c_char,
    src_vocab_path: *const c_char,
    trg_vocab_path: *const c_char,
) -> *mut LingojetEngine {
    guard(std::ptr::null_mut(), || {
        // SAFETY: the caller's contract above.
        let (model, src, trg) = unsafe {
            (
                utf8(model_path, "model_path")?,
                utf8(src_vocab_path, "src_vocab_path")?,
                utf8(trg_vocab_path, "trg_vocab_path")?,
            )
        };
        #[cfg(feature = "mmap")]
        let engine = Engine::load_mmapped(model, src, trg)?;
        #[cfg(not(feature = "mmap"))]
        let engine = Engine::load(model, src, trg)?;
        Ok(Box::into_raw(Box::new(LingojetEngine {
            engine: Some(engine),
        })))
    })
}

/// Load a model from memory: the bytes of the model and of the source and
/// target vocabularies, copied by the call (the buffers can be freed after).
/// Returns NULL on failure (see `lingojet_last_error`).
///
/// # Safety
/// Each pointer is valid for reads of its length.
#[no_mangle]
pub unsafe extern "C" fn lingojet_engine_from_bytes(
    model: *const u8,
    model_len: usize,
    src_vocab: *const u8,
    src_vocab_len: usize,
    trg_vocab: *const u8,
    trg_vocab_len: usize,
) -> *mut LingojetEngine {
    guard(std::ptr::null_mut(), || {
        for (pointer, what) in [
            (model, "model"),
            (src_vocab, "src_vocab"),
            (trg_vocab, "trg_vocab"),
        ] {
            if pointer.is_null() {
                return Err(format!("{what} is NULL"));
            }
        }
        // SAFETY: non-null, and valid for their lengths by the caller's contract.
        let (model, src, trg) = unsafe {
            (
                std::slice::from_raw_parts(model, model_len),
                std::slice::from_raw_parts(src_vocab, src_vocab_len),
                std::slice::from_raw_parts(trg_vocab, trg_vocab_len),
            )
        };
        let engine = Engine::from_bytes(model, src, trg)?;
        Ok(Box::into_raw(Box::new(LingojetEngine {
            engine: Some(engine),
        })))
    })
}

/// Spread the sentences of each `lingojet_translate*` call over `threads`
/// cores (0: all of them). The output does not change. Returns 0, or -1 on
/// failure (see `lingojet_last_error`), such as a build without the `threads`
/// feature.
///
/// # Safety
/// `engine` is NULL or a live engine, not in use by another thread meanwhile.
#[no_mangle]
pub unsafe extern "C" fn lingojet_engine_set_threads(
    engine: *mut LingojetEngine,
    threads: usize,
) -> c_int {
    guard(-1, || {
        // SAFETY: null or live, and not shared meanwhile, by the caller's contract.
        let handle = unsafe { engine.as_mut() }.ok_or_else(|| "the engine is NULL".to_owned())?;
        #[cfg(feature = "threads")]
        {
            let current = handle
                .engine
                .take()
                .ok_or_else(|| "the engine is NULL".to_owned())?;
            handle.engine = Some(current.with_threads(threads));
            Ok(0)
        }
        #[cfg(not(feature = "threads"))]
        {
            let _ = (handle, threads);
            Err("this build of Lingojet has no `threads` feature".to_owned())
        }
    })
}

/// Free an engine. NULL is accepted.
///
/// # Safety
/// `engine` is NULL or a live engine, not used again after.
#[no_mangle]
pub unsafe extern "C" fn lingojet_engine_free(engine: *mut LingojetEngine) {
    if !engine.is_null() {
        // SAFETY: a live engine from Box::into_raw, freed once by contract.
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// Translate `text`, of any length: it is cut into sentences, translated
/// together, and put back together with its spacing. Returns a new string to
/// free with `lingojet_string_free`, or NULL on failure (see
/// `lingojet_last_error`).
///
/// # Safety
/// `engine` is NULL or a live engine; `text` is NULL or a NUL-terminated
/// string.
#[no_mangle]
pub unsafe extern "C" fn lingojet_translate(
    engine: *const LingojetEngine,
    text: *const c_char,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: the caller's contract above.
        let (engine, text) = unsafe { (engine_of(engine)?, utf8(text, "text")?) };
        let translated = engine.translate_texts(&[text]).pop().unwrap_or_default();
        to_c(translated)
    })
}

/// Translate `count` texts, the sentences of all of them together (faster
/// than one call per text). On success, writes `count` new strings into
/// `translations` (each to free with `lingojet_string_free`) and returns 0;
/// on failure writes nothing and returns -1 (see `lingojet_last_error`).
///
/// # Safety
/// `engine` is NULL or a live engine; `texts` holds `count` NUL-terminated
/// strings and `translations` has room for `count` pointers (both may be NULL
/// when `count` is 0).
#[no_mangle]
pub unsafe extern "C" fn lingojet_translate_batch(
    engine: *const LingojetEngine,
    texts: *const *const c_char,
    count: usize,
    translations: *mut *mut c_char,
) -> c_int {
    guard(-1, || {
        if count == 0 {
            return Ok(0);
        }
        if texts.is_null() || translations.is_null() {
            return Err("texts or translations is NULL".to_owned());
        }
        // SAFETY: the caller's contract above.
        let engine = unsafe { engine_of(engine)? };
        // SAFETY: `texts` holds `count` pointers by contract.
        let pointers = unsafe { std::slice::from_raw_parts(texts, count) };
        let sources = pointers
            .iter()
            .enumerate()
            // SAFETY: each is a NUL-terminated string by contract.
            .map(|(index, text)| unsafe { utf8(*text, &format!("texts[{index}]")) })
            .collect::<Result<Vec<&str>, String>>()?;
        let outputs = engine
            .translate_texts(&sources)
            .into_iter()
            .map(|text| {
                CString::new(text).map_err(|_| "a translation contains a NUL byte".to_owned())
            })
            .collect::<Result<Vec<CString>, String>>()?;
        for (index, output) in outputs.into_iter().enumerate() {
            // SAFETY: `translations` has room for `count` pointers by contract.
            unsafe { *translations.add(index) = output.into_raw() };
        }
        Ok(0)
    })
}

/// Free a string Lingojet returned. NULL is accepted.
///
/// # Safety
/// `text` is NULL or a string from `lingojet_translate*`, not used again after.
#[no_mangle]
pub unsafe extern "C" fn lingojet_string_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: from CString::into_raw, freed once by contract.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// Why the last call that failed on this thread failed. Valid until the next
/// failing call on the same thread; empty if none failed.
#[no_mangle]
pub extern "C" fn lingojet_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().as_ptr())
}

/// The CPU kernel translations run on ("i8mm+neon64", "avx2", "scalar"...).
#[no_mangle]
pub extern "C" fn lingojet_kernel() -> *const c_char {
    static NAMES: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| CString::new(kernel_name()).unwrap_or_default())
        .as_ptr()
}

fn kernel_name() -> &'static str {
    #[cfg(any(feature = "gemmology", fast_gemm))]
    {
        crate::gemm::backend()
    }
    #[cfg(not(any(feature = "gemmology", fast_gemm)))]
    {
        "scalar"
    }
}

/// The version of Lingojet, as "major.minor.patch".
#[no_mangle]
pub extern "C" fn lingojet_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}
