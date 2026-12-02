//! Where the end-to-end tests find their translation models, and what they do
//! without them.
//!
//! The models live in `models/<pair>/` at the root of the crate (ignored by
//! git), filled by `scripts/fetch_test_models.py`. A test that does not find
//! its model is skipped, unless `LINGOJET_REQUIRE_MODELS` is set (CI): then it
//! fails, so that a green run proves the translations were actually checked.

/// The folder of the test models of `$pair` ("enfr"), at compile time, joined
/// with `$file`.
#[macro_export]
macro_rules! model_file {
    ($pair:literal, $file:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/models/", $pair, "/", $file)
    };
}

/// A model the test needs is missing (`what` says which): skip, or fail when
/// `LINGOJET_REQUIRE_MODELS` is set.
pub fn absent(what: &str) {
    if std::env::var_os("LINGOJET_REQUIRE_MODELS").is_some_and(|value| !value.is_empty()) {
        panic!(
            "LINGOJET_REQUIRE_MODELS is set but {what} is absent: \
             run scripts/fetch_test_models.py"
        );
    }
    eprintln!("skipping: {what} absent (run scripts/fetch_test_models.py)");
}
