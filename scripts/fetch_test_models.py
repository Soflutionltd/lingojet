#!/usr/bin/env python3
"""Download the translation models the tests run on into `models/<pair>/`.

The end-to-end tests (`tests/translate.rs`, `tests/batched_*.rs`, ...) need
real models. This fetches the released English to French, English to
Russian and French to English models from Mozilla's registry and writes them
uncompressed under `models/enfr/`, `models/enru/` and `models/fren/` (ignored
by git); French to English and English to Russian also make a pivot, French
to Russian, for tests/html.rs. Each file is checked by the CRC of its gzip
download and, where the registry lists one (the model), by its SHA-256. Files already present (and matching that SHA-256) are kept.

    python3 scripts/fetch_test_models.py

Then run the tests with LINGOJET_REQUIRE_MODELS=1 to make a missing model a
failure rather than a skipped test.
"""

import gzip
import hashlib
import json
import pathlib
import sys
import urllib.request

REGISTRY = (
    "https://storage.googleapis.com/"
    "moz-fx-translations-data--303e-prod-translations-data/db/models.json"
)
PAIRS = ["en-fr", "en-ru", "fr-en"]
STATUSES = ["Release", "Release Desktop", "Release Android"]
ROOT = pathlib.Path(__file__).resolve().parent.parent / "models"


def fetch(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "lingojet-tests"})
    with urllib.request.urlopen(request, timeout=300) as response:
        return response.read()


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> int:
    registry = json.loads(fetch(REGISTRY))
    base = registry["baseUrl"]
    for pair in PAIRS:
        # Some pairs are released per platform only (en-ru: "Release Desktop"
        # and "Release Android"). The en-ru references in tests/decoder_seed.rs
        # were made with translator-cli on the desktop model, so it comes first.
        models = registry["models"].get(pair, [])
        released = [
            model
            for status in STATUSES
            for model in models
            if model.get("releaseStatus") == status
        ]
        if not released:
            print(f"{pair}: no released model in the registry", file=sys.stderr)
            return 1
        folder = ROOT / pair.replace("-", "")
        folder.mkdir(parents=True, exist_ok=True)
        for kind, file in released[0]["files"].items():
            name = file["path"].rsplit("/", 1)[-1].removesuffix(".gz")
            target = folder / name
            expected = file.get("uncompressedHash")
            if target.is_file() and (expected is None or sha256(target.read_bytes()) == expected):
                print(f"{pair} {name}: present")
                continue
            # gzip.decompress checks the CRC of the download.
            data = gzip.decompress(fetch(f"{base}/{file['path']}"))
            if expected is not None and sha256(data) != expected:
                print(f"{pair} {name}: not the file the registry lists", file=sys.stderr)
                return 1
            partial = target.with_suffix(target.suffix + ".part")
            partial.write_bytes(data)
            partial.replace(target)
            print(f"{pair} {name}: {len(data) / 1e6:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
