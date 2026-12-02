/* The C interface end to end: compiled against include/lingojet.h, linked
 * with liblingojet, run on a real model by scripts/c_smoke.py.
 *
 *   smoke <model.bin> <vocab.spm>
 *
 * Exits 0 when every check passes, 1 at the first that fails. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "lingojet.h"

static int failures = 0;

static void check(int ok, const char *what) {
  if (!ok) {
    fprintf(stderr, "FAILED: %s (last error: %s)\n", what, lingojet_last_error());
    failures++;
  }
}

static unsigned char *read_file(const char *path, size_t *len) {
  FILE *file = fopen(path, "rb");
  unsigned char *bytes = NULL;
  long size;
  if (!file) return NULL;
  if (fseek(file, 0, SEEK_END) == 0 && (size = ftell(file)) >= 0 &&
      fseek(file, 0, SEEK_SET) == 0) {
    bytes = (unsigned char *)malloc(size > 0 ? (size_t)size : 1);
    if (bytes && fread(bytes, 1, (size_t)size, file) != (size_t)size) {
      free(bytes);
      bytes = NULL;
    }
    *len = (size_t)size;
  }
  fclose(file);
  return bytes;
}

int main(int argc, char **argv) {
  const char *texts[2];
  char *translations[2] = {NULL, NULL};
  LingojetEngine *engine;
  LingojetEngine *from_bytes;
  char *text;
  unsigned char *model_bytes, *vocab_bytes;
  size_t model_len = 0, vocab_len = 0;

  if (argc != 3) {
    fprintf(stderr, "usage: smoke <model.bin> <vocab.spm>\n");
    return 2;
  }
  printf("lingojet %s, kernel %s\n", lingojet_version(), lingojet_kernel());
  check(strlen(lingojet_version()) > 0, "a version");
  check(strlen(lingojet_kernel()) > 0, "a kernel name");

  /* A failure returns NULL and says why. */
  check(lingojet_engine_load("no/such/model.bin", argv[2], argv[2]) == NULL,
        "loading a missing model fails");
  check(strlen(lingojet_last_error()) > 0, "the failure is explained");
  check(lingojet_translate(NULL, "Hello") == NULL, "a NULL engine is refused");

  engine = lingojet_engine_load(argv[1], argv[2], argv[2]);
  check(engine != NULL, "the model loads");
  if (!engine) return 1;
  check(lingojet_engine_set_threads(engine, 0) == 0, "threads are set");

  text = lingojet_translate(engine, "Hello world.");
  check(text && strcmp(text, "Bonjour le monde.") == 0, "Hello world. translates");
  if (text) printf("%s\n", text);
  lingojet_string_free(text);

  text = lingojet_translate(engine, "Hello world. The meeting is at ten.");
  check(text && strstr(text, "Bonjour le monde.") == text, "a paragraph translates");
  lingojet_string_free(text);

  check(lingojet_translate(engine, "\xff\xfe") == NULL, "invalid UTF-8 is refused");

  texts[0] = "Hello world.";
  texts[1] = "";
  check(lingojet_translate_batch(engine, texts, 2, translations) == 0, "a batch translates");
  check(translations[0] && strcmp(translations[0], "Bonjour le monde.") == 0,
        "the batch's first text");
  check(translations[1] && strcmp(translations[1], "") == 0, "the batch's empty text");
  lingojet_string_free(translations[0]);
  lingojet_string_free(translations[1]);
  check(lingojet_translate_batch(engine, NULL, 0, NULL) == 0, "an empty batch");

  model_bytes = read_file(argv[1], &model_len);
  vocab_bytes = read_file(argv[2], &vocab_len);
  check(model_bytes && vocab_bytes, "the model files read");
  from_bytes = lingojet_engine_from_bytes(model_bytes, model_len, vocab_bytes, vocab_len,
                                          vocab_bytes, vocab_len);
  free(model_bytes);
  free(vocab_bytes);
  check(from_bytes != NULL, "the model loads from memory");
  text = from_bytes ? lingojet_translate(from_bytes, "Hello world.") : NULL;
  check(text && strcmp(text, "Bonjour le monde.") == 0, "the model from memory translates");
  lingojet_string_free(text);

  lingojet_engine_free(from_bytes);
  lingojet_engine_free(engine);
  lingojet_engine_free(NULL);
  lingojet_string_free(NULL);

  if (failures) {
    fprintf(stderr, "%d check(s) failed\n", failures);
    return 1;
  }
  printf("all checks passed\n");
  return 0;
}
