/* Lingojet: on-device machine translation. MPL 2.0.
 * The C interface of the engine, generated from src/capi.rs by cbindgen
 * (cbindgen --config cbindgen.toml --output include/lingojet.h src/capi.rs).
 *
 * Link with liblingojet (cargo build --release --features capi). Strings are
 * UTF-8 and NUL-terminated; a failing call returns NULL or -1 and leaves a
 * message for lingojet_last_error(). */

#ifndef LINGOJET_H
#define LINGOJET_H

#include <stddef.h>
#include <stdint.h>

// A loaded translation model, one language direction. Opaque.
typedef struct LingojetEngine LingojetEngine;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Load a model from its files: the model (`model.*.intgemm*.bin`) and the
// source and target vocabularies (`*.spm`, the same file for most pairs).
// The model is memory-mapped where the platform allows it. Returns NULL on
// failure (see `lingojet_last_error`).
//
// # Safety
// Each path is NULL or a NUL-terminated UTF-8 string.
struct LingojetEngine *lingojet_engine_load(const char *model_path,
                                            const char *src_vocab_path,
                                            const char *trg_vocab_path);

// Load a model from memory: the bytes of the model and of the source and
// target vocabularies, copied by the call (the buffers can be freed after).
// Returns NULL on failure (see `lingojet_last_error`).
//
// # Safety
// Each pointer is valid for reads of its length.
struct LingojetEngine *lingojet_engine_from_bytes(const uint8_t *model,
                                                  size_t model_len,
                                                  const uint8_t *src_vocab,
                                                  size_t src_vocab_len,
                                                  const uint8_t *trg_vocab,
                                                  size_t trg_vocab_len);

// Spread the sentences of each `lingojet_translate*` call over `threads`
// cores (0: all of them). The output does not change. Returns 0, or -1 on
// failure (see `lingojet_last_error`), such as a build without the `threads`
// feature.
//
// # Safety
// `engine` is NULL or a live engine, not in use by another thread meanwhile.
int lingojet_engine_set_threads(struct LingojetEngine *engine, size_t threads);

// Free an engine. NULL is accepted.
//
// # Safety
// `engine` is NULL or a live engine, not used again after.
void lingojet_engine_free(struct LingojetEngine *engine);

// Translate `text`, of any length: it is cut into sentences, translated
// together, and put back together with its spacing. Returns a new string to
// free with `lingojet_string_free`, or NULL on failure (see
// `lingojet_last_error`).
//
// # Safety
// `engine` is NULL or a live engine; `text` is NULL or a NUL-terminated
// string.
char *lingojet_translate(const struct LingojetEngine *engine, const char *text);

// Translate `count` texts, the sentences of all of them together (faster
// than one call per text). On success, writes `count` new strings into
// `translations` (each to free with `lingojet_string_free`) and returns 0;
// on failure writes nothing and returns -1 (see `lingojet_last_error`).
//
// # Safety
// `engine` is NULL or a live engine; `texts` holds `count` NUL-terminated
// strings and `translations` has room for `count` pointers (both may be NULL
// when `count` is 0).
int lingojet_translate_batch(const struct LingojetEngine *engine,
                             const char *const *texts,
                             size_t count,
                             char **translations);

// Free a string Lingojet returned. NULL is accepted.
//
// # Safety
// `text` is NULL or a string from `lingojet_translate*`, not used again after.
void lingojet_string_free(char *text);

// Why the last call that failed on this thread failed. Valid until the next
// failing call on the same thread; empty if none failed.
const char *lingojet_last_error(void);

// The CPU kernel translations run on ("i8mm+neon64", "avx2", "scalar"...).
const char *lingojet_kernel(void);

// The version of Lingojet, as "major.minor.patch".
const char *lingojet_version(void);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* LINGOJET_H */
