#!/usr/bin/env python3
"""Build liblingojet with the C interface, compile tests/c/smoke.c against
include/lingojet.h, link it shared and (outside Windows) static, and run it on
the en-fr test model (scripts/fetch_test_models.py).

    python3 scripts/c_smoke.py [extra cargo features]

Uses `cc` (or $CC) on macOS and Linux, `cl` on Windows, with every warning
turned into an error. Exits non-zero when anything fails.
"""

import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FEATURES = ",".join(["fast", "threads", "icu-segmenter", "capi", *sys.argv[1:]])
MODEL = ROOT / "models" / "enfr" / "model.enfr.intgemm.alphas.bin"
VOCAB = ROOT / "models" / "enfr" / "vocab.enfr.spm"
RELEASE = ROOT / "target" / "release"
OUT = ROOT / "target" / "c-smoke"


def run(command, **kwargs):
    print("+", " ".join(str(part) for part in command), flush=True)
    return subprocess.run(command, check=True, cwd=ROOT, **kwargs)


def native_static_libs() -> list[str]:
    """The system libraries the static library needs, as rustc reports them."""
    result = run(
        ["cargo", "--color", "never", "rustc", "--release", "--features", FEATURES, "--lib",
         "--crate-type", "staticlib", "--", "--print", "native-static-libs"],
        capture_output=True, text=True,
    )
    for line in result.stderr.splitlines():
        if "native-static-libs:" in line:
            # Without the terminal colours CI may force on cargo.
            plain = re.sub(r"\x1b\[[0-9;]*m", "", line)
            libraries = plain.split("native-static-libs:", 1)[1].split()
            # The compiler driver links libSystem on macOS already.
            return [library for library in libraries if library != "-lSystem"]
    raise SystemExit("rustc did not print the native static libraries")


def main() -> int:
    if not MODEL.is_file() or not VOCAB.is_file():
        raise SystemExit("the en-fr test model is missing: run scripts/fetch_test_models.py")
    run(["cargo", "build", "--release", "--features", FEATURES])
    OUT.mkdir(parents=True, exist_ok=True)
    source = ROOT / "tests" / "c" / "smoke.c"
    include = ROOT / "include"
    runs = []
    if platform.system() == "Windows":
        exe = OUT / "smoke.exe"
        run(["cl", "/nologo", "/W4", "/WX", "/D_CRT_SECURE_NO_WARNINGS", f"/I{include}", str(source),
             f"/Fe{exe}", f"/Fo{OUT}\\", str(RELEASE / "lingojet.dll.lib")])
        shutil.copy(RELEASE / "lingojet.dll", OUT / "lingojet.dll")
        runs.append(exe)
    else:
        cc = os.environ.get("CC", "cc")
        warnings = ["-std=c11", "-Wall", "-Wextra", "-Wpedantic", "-Werror"]
        shared = OUT / "smoke-shared"
        run([cc, *warnings, f"-I{include}", str(source), "-o", str(shared),
             f"-L{RELEASE}", "-llingojet", f"-Wl,-rpath,{RELEASE}"])
        runs.append(shared)
        static = OUT / "smoke-static"
        run([cc, *warnings, f"-I{include}", str(source), "-o", str(static),
             str(RELEASE / "liblingojet.a"), *native_static_libs()])
        runs.append(static)
        # The header also compiles as C++.
        cxx = os.environ.get("CXX", "c++")
        run([cxx, "-x", "c++", "-std=c++17", "-Wall", "-Wextra", "-Werror",
             f"-I{include}", "-fsyntax-only", str(source)])
    for exe in runs:
        run([str(exe), str(MODEL), str(VOCAB)])
    return 0


if __name__ == "__main__":
    sys.exit(main())
