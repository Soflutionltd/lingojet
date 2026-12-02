// Compiles the gemmology SIMD shim (src/gemmology_shim.cpp) when the `gemmology`
// feature is on, once per kernel variant the target architecture has (below),
// each with its own instruction-set flags and symbol suffix. src/gemm.rs picks the
// best variant the CPU runs at startup. For every variant built it emits
// `--cfg lingojet_kernel_<name>`, and `--cfg gemmology_simd` when at least one
// was; a variant that fails to build is left out *without failing the build*, and
// with none the portable scalar kernel is used, so the fast default still builds
// and runs on any target.
//
// Setting LINGOJET_REQUIRE_SIMD flips that leniency into a hard error: any variant
// of the target that is not built (unsupported arch, missing headers, a failed
// C++ build, `portable`) becomes a panic. CI sets it so a green build proves every
// kernel is actually compiled rather than silently absent.
//
// The gemmology/xsimd headers are vendored under vendor/; GEMMOLOGY_DIR /
// XSIMD_INCLUDE_DIR override the include paths.

/// The kernels of a target architecture: name (cfg and symbol suffix), the
/// shim's define, and the compiler flags enabling its instructions.
const AARCH64_KERNELS: &[(&str, &str, &[&str])] = &[
    // -march=armv8.4-a+i8mm enables __ARM_FEATURE_MATMUL_INT8 (usdot).
    ("i8mm", "LINGOJET_GEMM_I8MM", &["-march=armv8.4-a+i8mm"]),
    (
        "dotprod",
        "LINGOJET_GEMM_DOTPROD",
        &["-march=armv8.2-a+dotprod"],
    ),
    ("neon", "LINGOJET_GEMM_NEON", &["-march=armv8-a"]),
];
/// 32-bit ARM: NEON, which every armeabi-v7a Android device has.
const ARM_KERNELS: &[(&str, &str, &[&str])] =
    &[("neon32", "LINGOJET_GEMM_NEON32", &["-mfpu=neon"])];
const X86_64_KERNELS: &[(&str, &str, &[&str])] = &[
    (
        "avx512vnni",
        "LINGOJET_GEMM_AVX512VNNI",
        &[
            "-mavx512f",
            "-mavx512cd",
            "-mavx512dq",
            "-mavx512bw",
            "-mavx512vnni",
        ],
    ),
    ("avxvnni", "LINGOJET_GEMM_AVXVNNI", &["-mavx2", "-mavxvnni"]),
    ("avx2", "LINGOJET_GEMM_AVX2", &["-mavx2"]),
    ("ssse3", "LINGOJET_GEMM_SSSE3", &["-mssse3"]),
];

use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(gemmology_simd)");
    for (name, _, _) in AARCH64_KERNELS
        .iter()
        .chain(ARM_KERNELS)
        .chain(X86_64_KERNELS)
    {
        println!("cargo::rustc-check-cfg=cfg(lingojet_kernel_{name})");
    }
    // `fast_gemm` is the single "a `gemm::PreparedB` fast path exists" switch the
    // engine/weights dispatch keys off. It is set by *either* accelerated backend:
    // the native gemmology FFI kernel (`gemmology_simd`, below) or the pure-Rust
    // wasm SIMD128 kernel (wasm32 target built with `+simd128`). Keeping them under
    // one cfg means the call sites don't fork per-backend.
    println!("cargo::rustc-check-cfg=cfg(fast_gemm)");
    println!("cargo:rerun-if-env-changed=LINGOJET_REQUIRE_SIMD");

    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    // The pure-Rust wasm SIMD128 int8 kernel needs no feature and no C++ toolchain:
    // it compiles whenever the wasm32 target is built with `simd128` enabled
    // (`-C target-feature=+simd128`). Detect it here so the plain scalar wasm build
    // keeps the scalar path. `portable` forces scalar everywhere.
    let target_features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    let wasm_simd128 = arch == "wasm32"
        && target_features.split(',').any(|f| f == "simd128")
        && std::env::var_os("CARGO_FEATURE_PORTABLE").is_none();
    if wasm_simd128 {
        // The SIMD kernel of this target is the Rust one: there is no native
        // kernel to build, and nothing falls back to scalar.
        println!("cargo::rustc-cfg=fast_gemm");
        return;
    }

    // When required, falling back to scalar is a build failure, not a warning.
    let require_simd =
        std::env::var_os("LINGOJET_REQUIRE_SIMD").is_some_and(|value| !value.is_empty());
    let bail = |reason: String| {
        if require_simd {
            panic!("lingojet: LINGOJET_REQUIRE_SIMD is set but {reason}");
        }
        println!(
            "cargo::warning=lingojet: {reason}; it is left out (the scalar kernel stands in)."
        );
    };

    // Scalar kernel unless the SIMD kernel is both requested and not opted out.
    if std::env::var_os("CARGO_FEATURE_GEMMOLOGY").is_none() {
        return;
    }
    if std::env::var_os("CARGO_FEATURE_PORTABLE").is_some() {
        bail("`portable` is set, which disables the SIMD kernel (no SIMD, no C++)".into());
        return;
    }

    let kernels = match arch.as_str() {
        "aarch64" => AARCH64_KERNELS,
        "x86_64" => X86_64_KERNELS,
        // NEON is part of the armeabi-v7a ABI, but optional on other 32-bit ARM
        // targets: its kernel is built only where the target guarantees it
        // (Android, or a `*neon*` target such as thumbv7neon-unknown-linux-
        // gnueabihf), so it never needs a runtime check (std has no stable one
        // for 32-bit ARM, nor a stable `neon` target feature to read here).
        "arm"
            if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android")
                || std::env::var("TARGET").is_ok_and(|target| target.contains("neon")) =>
        {
            ARM_KERNELS
        }
        "arm" => {
            bail("this 32-bit ARM target does not guarantee NEON".into());
            return;
        }
        _ => {
            bail(format!("no SIMD kernel wired for `{arch}` yet"));
            return;
        }
    };

    let vendor = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("vendor");
    let gemmology = std::env::var_os("GEMMOLOGY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| vendor.join("gemmology"));
    let xsimd = std::env::var_os("XSIMD_INCLUDE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| vendor.join("xsimd/include"));

    let header = gemmology.join("gemmology.h");
    if !header.exists() {
        bail(format!(
            "gemmology headers not found at {}",
            header.display()
        ));
        return;
    }

    println!("cargo:rerun-if-changed=src/gemmology_shim.cpp");
    println!("cargo:rerun-if-changed=src/gemm_pool.cpp");
    println!("cargo:rerun-if-changed={}", header.display());
    println!("cargo:rerun-if-env-changed=GEMMOLOGY_DIR");
    println!("cargo:rerun-if-env-changed=XSIMD_INCLUDE_DIR");

    // Intra-op GEMM parallelism (feature `gemm-threads`): one pool shared by the
    // kernels, compiled with the baseline instruction set (see gemm_pool.cpp).
    let threads = std::env::var_os("CARGO_FEATURE_GEMM_THREADS").is_some();
    if threads {
        let pool = cc::Build::new()
            .cpp(true)
            .std("c++17")
            .opt_level(3)
            .file("src/gemm_pool.cpp")
            .try_compile("lingojet_gemm_pool");
        if let Err(e) = pool {
            bail(format!("the GEMM thread pool did not build ({e})"));
            return;
        }
    }

    // The kernels are built with GCC/Clang-style flags (-mavx2, -march=...).
    // Microsoft's cl.exe has no equivalent for most of them, so on an MSVC
    // target the kernels are built with clang-cl (the LLVM component of Visual
    // Studio) when it is installed, and left out otherwise.
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let clang_cl = msvc
        && std::process::Command::new("clang-cl")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
    // clang-cl and Microsoft's ARM64 headers both define the NEON types
    // (arm64_neon.h against Clang's arm_neon.h), so the ARM kernels do not
    // build there yet.
    if msvc && arch == "aarch64" {
        bail("the ARM kernels do not build against Microsoft's ARM64 headers yet".into());
        return;
    }
    if msvc && !clang_cl && !cc::Build::new().get_compiler().is_like_clang() {
        bail("the SIMD kernels need clang-cl on MSVC targets (install the LLVM tools of Visual Studio)".into());
        return;
    }

    let mut built = 0;
    for (name, define, flags) in kernels {
        let mut build = cc::Build::new();
        if clang_cl {
            build.compiler("clang-cl");
        }
        if msvc {
            // Microsoft's C++ library checks the Clang version it was released
            // with; the clang-cl Visual Studio or the runner installs may be
            // older. The shim uses none of what changed.
            build.define("_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH", None);
        }
        build
            .cpp(true)
            .std("c++17")
            .define(define, None)
            .define("LINGOJET_SUFFIX", Some(format!("_{name}").as_str()))
            .opt_level(3)
            .include(&gemmology)
            .include(&xsimd)
            .file("src/gemmology_shim.cpp");
        // Clang targets the platform's default CPU on top of -march (an Apple M1
        // for macOS), which would let a variant use instructions beyond its own
        // set: start it from the generic CPU instead.
        let compiler = build.get_compiler();
        // clang-cl takes Clang's own options behind /clang:.
        let flag_for = |flag: &str| {
            if compiler.is_like_msvc() {
                format!("/clang:{flag}")
            } else {
                flag.to_owned()
            }
        };
        if arch == "aarch64" && compiler.is_like_clang() {
            build.flag(flag_for("-mcpu=generic"));
        }
        // float(acc) * unquant + bias, rounded twice as the scalar kernel does:
        // GCC would otherwise fuse it into one multiply-add, which rounds once
        // and can flip a near-tie word of a translation.
        build.flag(flag_for("-ffp-contract=off"));
        // GCC notes, on aarch64, that std::pair is passed differently since
        // GCC 10.1 (in a vendored xsimd helper): irrelevant to code built by
        // one compiler, whose exported functions take no std::pair.
        if arch == "aarch64" && compiler.is_like_gnu() {
            build.flag("-Wno-psabi");
        }
        for flag in *flags {
            build.flag(flag_for(flag));
        }
        if threads {
            build.define("LINGOJET_GEMM_THREADS", None);
        }
        match build.try_compile(&format!("gemmology_shim_{name}")) {
            Ok(()) => {
                println!("cargo::rustc-cfg=lingojet_kernel_{name}");
                built += 1;
            }
            Err(e) => bail(format!("the {name} kernel did not build ({e})")),
        }
    }
    if built > 0 {
        println!("cargo::rustc-cfg=gemmology_simd");
        // Native FFI kernel is live: the shared "fast PreparedB exists" switch.
        println!("cargo::rustc-cfg=fast_gemm");
    }
}
