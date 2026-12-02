//! Accelerated int8 GEMM for the shifted int8 affine (`int8shiftAlphaAll`).
//!
//! [`PreparedB`] holds a weight transformed once into a register-blocked int8
//! layout; [`PreparedB::matmul`] then runs the SIMD GEMM. It computes the same
//! result as [`crate::ops::intgemm_affine`] — the scalar kernel validated against
//! the marian oracle — so `tests/gemm_parity.rs` pins this path to that scalar
//! reference (and thus, transitively, to the oracle).
//!
//! Three implementations behind one surface (`PreparedB::{new, matmul, read_row}`
//! + `backend`), selected at compile time in this precedence:
//! 1. **`gemmology_simd`**: the vendored gemmology SIMD kernels via FFI
//!    (`src/gemmology_shim.cpp`), compiled once per instruction set by `build.rs`
//!    (aarch64: i8mm, dotprod, NEON; x86_64: AVX-512 VNNI, AVX-VNNI, AVX2,
//!    SSSE3). The fastest one the CPU runs is picked at startup, so one binary
//!    is fast on an Apple M1 or an old PC as on the latest chips.
//! 2. **wasm SIMD128** — a pure-Rust kernel (`core::arch::wasm32`, `dot_i16x8_s`),
//!    when the target is `wasm32` built with `+simd128` and gemmology is not live.
//! 3. **scalar stub** — otherwise; [`PreparedB::new`] always returns `None`, so
//!    callers use [`crate::ops::intgemm_affine`].

#[cfg(gemmology_simd)]
mod imp {
    use std::os::raw::{c_char, c_void};
    use std::sync::OnceLock;

    /// One compiled variant of the shim (see `build.rs` and
    /// `gemmology_shim.cpp`): its entry points and whether this CPU runs it.
    pub(super) struct Kernel {
        runs: fn() -> bool,
        prepare_b: unsafe extern "C" fn(*const i8, usize, usize) -> *mut c_void,
        free_b: unsafe extern "C" fn(*mut c_void),
        multiply: unsafe extern "C" fn(*mut c_void, *const u8, usize, f32, *const f32, *mut f32),
        prepared_bytes: unsafe extern "C" fn() -> usize,
        read_row: unsafe extern "C" fn(*const c_void, usize, *mut i8),
        backend_name: unsafe extern "C" fn() -> *const c_char,
        gemm_threads: unsafe extern "C" fn() -> usize,
    }

    impl Kernel {
        /// The kernel's name, read from the compiled shim itself ("i8mm+neon64",
        /// "dotprod+neon64", "avx2", ...), so it cannot be faked from Rust.
        fn name(&self) -> &'static str {
            // SAFETY: the shim returns a pointer to a static, NUL-terminated
            // string, valid for the whole program.
            let name = unsafe { std::ffi::CStr::from_ptr((self.backend_name)()) };
            name.to_str().unwrap_or("unknown")
        }
    }

    /// Declares the entry points of the shim variant compiled with `suffix`.
    macro_rules! kernel {
        ($module:ident, $suffix:literal, $runs:expr) => {
            mod $module {
                use std::os::raw::{c_char, c_void};

                extern "C" {
                    #[link_name = concat!("gemmology_prepare_b_", $suffix)]
                    fn prepare_b(b_transposed: *const i8, n: usize, k: usize) -> *mut c_void;
                    #[link_name = concat!("gemmology_free_b_", $suffix)]
                    fn free_b(handle: *mut c_void);
                    #[link_name = concat!("gemmology_multiply_", $suffix)]
                    fn multiply(
                        handle: *mut c_void,
                        a: *const u8,
                        m: usize,
                        unquant: f32,
                        bias: *const f32,
                        out: *mut f32,
                    );
                    #[link_name = concat!("gemmology_prepared_bytes_", $suffix)]
                    fn prepared_bytes() -> usize;
                    #[link_name = concat!("gemmology_read_row_", $suffix)]
                    fn read_row(handle: *const c_void, id: usize, out: *mut i8);
                    #[link_name = concat!("gemmology_backend_name_", $suffix)]
                    fn backend_name() -> *const c_char;
                    #[link_name = concat!("gemmology_gemm_threads_", $suffix)]
                    fn gemm_threads() -> usize;
                }

                pub(in super::super) const KERNEL: super::Kernel = super::Kernel {
                    runs: $runs,
                    prepare_b,
                    free_b,
                    multiply,
                    prepared_bytes,
                    read_row,
                    backend_name,
                    gemm_threads,
                };
            }
        };
    }

    // The instructions each kernel needs, checked once at runtime (std caches
    // the CPU features). A kernel run without them would stop on an illegal
    // instruction: an Apple M1 has dotprod but not i8mm, an old PC SSSE3 but not
    // AVX2.
    #[cfg(lingojet_kernel_i8mm)]
    kernel!(i8mm, "i8mm", || std::arch::is_aarch64_feature_detected!(
        "i8mm"
    ));
    #[cfg(lingojet_kernel_dotprod)]
    kernel!(
        dotprod,
        "dotprod",
        || std::arch::is_aarch64_feature_detected!("dotprod")
    );
    #[cfg(lingojet_kernel_neon)]
    kernel!(neon, "neon", || std::arch::is_aarch64_feature_detected!(
        "neon"
    ));
    // build.rs builds it only for targets that guarantee NEON (armeabi-v7a).
    #[cfg(lingojet_kernel_neon32)]
    kernel!(neon32, "neon32", || true);
    #[cfg(lingojet_kernel_avx512vnni)]
    kernel!(avx512vnni, "avx512vnni", || {
        is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512cd")
            && is_x86_feature_detected!("avx512dq")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vnni")
    });
    #[cfg(lingojet_kernel_avxvnni)]
    kernel!(avxvnni, "avxvnni", || is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("avxvnni"));
    #[cfg(lingojet_kernel_avx2)]
    kernel!(avx2, "avx2", || is_x86_feature_detected!("avx2"));
    #[cfg(lingojet_kernel_ssse3)]
    kernel!(ssse3, "ssse3", || is_x86_feature_detected!("ssse3"));

    /// The compiled kernels, fastest first.
    const KERNELS: &[Kernel] = &[
        #[cfg(lingojet_kernel_i8mm)]
        i8mm::KERNEL,
        #[cfg(lingojet_kernel_dotprod)]
        dotprod::KERNEL,
        #[cfg(lingojet_kernel_neon)]
        neon::KERNEL,
        #[cfg(lingojet_kernel_neon32)]
        neon32::KERNEL,
        #[cfg(lingojet_kernel_avx512vnni)]
        avx512vnni::KERNEL,
        #[cfg(lingojet_kernel_avxvnni)]
        avxvnni::KERNEL,
        #[cfg(lingojet_kernel_avx2)]
        avx2::KERNEL,
        #[cfg(lingojet_kernel_ssse3)]
        ssse3::KERNEL,
    ];

    fn runnable() -> impl Iterator<Item = &'static Kernel> {
        KERNELS.iter().filter(|kernel| (kernel.runs)())
    }

    /// The kernel every [`PreparedB::new`] uses: the fastest one this CPU runs,
    /// or the one named by `LINGOJET_KERNEL` (a name from
    /// [`available_kernels`] such as `dotprod+neon64`, or `scalar`, to compare
    /// kernels on one machine; empty means unset). `None` when the CPU runs none
    /// of them: the scalar kernel stands in.
    ///
    /// # Panics
    /// If `LINGOJET_KERNEL` names a kernel this build or this CPU lacks.
    fn selected() -> Option<&'static Kernel> {
        static SELECTED: OnceLock<Option<&'static Kernel>> = OnceLock::new();
        *SELECTED.get_or_init(|| match std::env::var("LINGOJET_KERNEL") {
            Ok(wanted) if wanted.is_empty() => runnable().next(),
            Ok(wanted) if wanted == "scalar" => None,
            Ok(wanted) => Some(by_name(&wanted).unwrap_or_else(|| {
                panic!(
                    "LINGOJET_KERNEL={wanted:?}, but this build and CPU run {:?}",
                    available_kernels()
                )
            })),
            Err(_) => runnable().next(),
        })
    }

    fn by_name(name: &str) -> Option<&'static Kernel> {
        runnable().find(|kernel| kernel.name() == name)
    }

    /// The names of the compiled kernels this CPU runs, fastest first.
    pub fn available_kernels() -> Vec<&'static str> {
        runnable().map(Kernel::name).collect()
    }

    /// Cores the intra-op GEMM pool will use (feature `gemm-threads` +
    /// `LINGOJET_GEMM_THREADS`): `1` = inert (sequential), `0` = feature not compiled.
    pub fn gemm_threads() -> usize {
        // SAFETY: reads a size from the shim; always valid.
        KERNELS
            .first()
            .map_or(0, |kernel| unsafe { (kernel.gemm_threads)() })
    }

    /// Total retained bytes of prepared-B weight buffers: the persistent C++
    /// allocations gemmology holds, which dhat (Rust-heap only) cannot see. For
    /// memory accounting.
    pub fn prepared_bytes() -> usize {
        // SAFETY: reads an atomic counter in each shim; always valid.
        KERNELS
            .iter()
            .map(|kernel| unsafe { (kernel.prepared_bytes)() })
            .sum()
    }

    /// The kernel the GEMMs run on ("i8mm+neon64", "dotprod+neon64", "avx2", ...),
    /// read from the compiled shim itself, or "scalar" when the CPU runs none of
    /// the compiled kernels. Lets callers and CI prove which kernel is live.
    pub fn backend() -> &'static str {
        selected().map_or("scalar", Kernel::name)
    }

    /// A weight matrix prepared once into gemmology's register-blocked int8 layout.
    ///
    /// Logically a transposed weight `[n, k]` (row-major, `w[col * k + kk]`), the
    /// same orientation [`crate::ops::intgemm_affine`] consumes. Owns aligned
    /// native memory freed on drop, by the kernel that prepared it.
    pub struct PreparedB {
        handle: *mut c_void,
        kernel: &'static Kernel,
        n: usize,
        k: usize,
    }

    impl PreparedB {
        /// Prepare a logical transposed int8 weight `[n, k]` for the selected
        /// kernel ([`backend`]). Returns `None` if the CPU runs no compiled kernel,
        /// or if `k` is not a multiple of the kernel's int8 register width (16 on
        /// ARM and SSSE3, 32 on AVX2, 64 on AVX-512): the caller then uses the
        /// scalar kernel.
        ///
        /// # Panics
        /// If `b_transposed.len() != n * k`.
        pub fn new(b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            assert_eq!(b_transposed.len(), n * k, "B length must be n * k");
            Self::prepare(selected()?, b_transposed, n, k)
        }

        /// Like [`PreparedB::new`], on the kernel named `kernel` (one of
        /// [`available_kernels`]) instead of the selected one. `None` if this
        /// build or CPU lacks it. For tests and benchmarks comparing kernels.
        ///
        /// # Panics
        /// If `b_transposed.len() != n * k`.
        pub fn new_on(kernel: &str, b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            assert_eq!(b_transposed.len(), n * k, "B length must be n * k");
            Self::prepare(by_name(kernel)?, b_transposed, n, k)
        }

        fn prepare(
            kernel: &'static Kernel,
            b_transposed: &[i8],
            n: usize,
            k: usize,
        ) -> Option<PreparedB> {
            // SAFETY: pointer/len are consistent with (n, k); the shim only reads
            // n*k bytes and copies them into its own buffer. The CPU runs `kernel`
            // (both callers only hand out runnable kernels).
            let handle = unsafe { (kernel.prepare_b)(b_transposed.as_ptr(), n, k) };
            (!handle.is_null()).then_some(PreparedB {
                handle,
                kernel,
                n,
                k,
            })
        }

        /// The name of the kernel this weight was prepared for.
        pub fn kernel(&self) -> &'static str {
            self.kernel.name()
        }

        /// `out[m, n] = unquant * (A[m,k] · W[k,n]) + bias[n]`, where `a` is the
        /// shifted uint8 activation `[m, k]` (row-major) and `bias` is the prepared
        /// bias of length `n`. Returns `[m, n]` row-major.
        ///
        /// # Panics
        /// If `a.len() != m * k` or `bias.len() != n`.
        pub fn matmul(&self, a: &[u8], m: usize, unquant: f32, bias: &[f32]) -> Vec<f32> {
            let mut out = Vec::new();
            self.matmul_into(a, m, unquant, bias, &mut out);
            out
        }

        /// [`matmul`] into a caller-owned buffer (resized to `[m, n]`), reused
        /// across calls to avoid a fresh allocation per GEMM.
        ///
        /// # Panics
        /// If `a.len() != m * k` or `bias.len() != n`.
        pub fn matmul_into(
            &self,
            a: &[u8],
            m: usize,
            unquant: f32,
            bias: &[f32],
            out: &mut Vec<f32>,
        ) {
            assert_eq!(a.len(), m * self.k, "A length must be m * k");
            assert_eq!(bias.len(), self.n, "bias length must be n");
            out.clear();
            out.resize(m * self.n, 0.0);
            // SAFETY: buffers match the shim's expected dimensions; `out` is sized
            // m*n and fully written. The shim mutates only its own C++ scratch.
            unsafe {
                (self.kernel.multiply)(
                    self.handle,
                    a.as_ptr(),
                    m,
                    unquant,
                    bias.as_ptr(),
                    out.as_mut_ptr(),
                );
            }
        }

        /// Read logical row `id` of the prepared weight back into `out` (length
        /// `k`), reversing the register-blocked pack. This lets a caller drop the
        /// raw int8 copy and serve row lookups (e.g. embeddings) out of this one
        /// packed buffer.
        ///
        /// # Panics
        /// If `out.len() != k` or `id >= n`.
        pub fn read_row(&self, id: usize, out: &mut [i8]) {
            assert_eq!(out.len(), self.k, "out length must be k");
            assert!(id < self.n, "row id {id} out of range (n = {})", self.n);
            // SAFETY: id < n and out has length k; the shim writes exactly k bytes
            // into out and only reads its own packed buffer.
            unsafe { (self.kernel.read_row)(self.handle, id, out.as_mut_ptr()) };
        }
    }

    impl Drop for PreparedB {
        fn drop(&mut self) {
            // SAFETY: `handle` came from this kernel's prepare_b and is freed
            // exactly once, by the same kernel.
            unsafe { (self.kernel.free_b)(self.handle) };
        }
    }

    // SAFETY: the packed weight buffer behind `handle` is written once by
    // prepare_b and is thereafter read-only: `matmul`/`read_row` only read it,
    // and the shim allocates its A/bias/output scratch per call (see
    // `gemmology_shim.cpp`), so it holds no shared mutable state. Concurrent calls
    // on the same `&PreparedB` from multiple threads therefore only perform
    // disjoint reads, which is sound. This lets an `Engine` be shared across worker
    // threads (feature `threads`) without duplicating the packed weights.
    unsafe impl Sync for PreparedB {}

    // SAFETY: `handle` is an owned heap block (`posix_memalign`, or
    // `_aligned_malloc` on Windows) that no thread-local state refers to, and
    // `free_b` releases it with the matching `free`, which any thread may call;
    // the shim's byte counter is atomic. Moving a `PreparedB` to another thread,
    // and dropping it there, is therefore sound: an `Engine` can be created on
    // one thread and used or dropped on another (the Swift and Kotlin bindings
    // need it).
    unsafe impl Send for PreparedB {}
}

/// Pure-Rust wasm SIMD128 int8 kernel (`core::arch::wasm32`). A third `PreparedB`
/// twin of [`crate::ops::intgemm_affine`], reached only when gemmology's FFI
/// kernel is absent and the wasm32 target was built with `+simd128`. No C++, no
/// emscripten. Because it accumulates products at full i32 precision (via
/// `i32x4.dot_i16x8_s`, no int16 intermediate), it is an *exact* backend — bit-
/// close to the scalar oracle on any input, like scalar / ARM usdot / x86 VNNI.
#[cfg(all(
    not(gemmology_simd),
    target_arch = "wasm32",
    target_feature = "simd128"
))]
mod imp {
    use core::arch::wasm32::*;

    /// Always 0 — this kernel is pure Rust with no persistent C++ allocation to
    /// account for (its packed buffer lives on the Rust heap, visible to dhat).
    pub fn prepared_bytes() -> usize {
        0
    }

    /// The wasm SIMD128 kernel is live. CI's `LINGOJET_REQUIRE_SIMD` gate asserts
    /// this is not `"scalar"` (see tests/gemm_parity.rs).
    pub fn backend() -> &'static str {
        "wasm-simd128"
    }

    /// Always 1 — single-threaded; wasm threads are out of scope (notes/12).
    pub fn gemm_threads() -> usize {
        1
    }

    /// The one kernel of this build.
    pub fn available_kernels() -> Vec<&'static str> {
        vec![backend()]
    }

    impl PreparedB {
        /// [`PreparedB::new`] when `kernel` names this build's one kernel.
        ///
        /// # Panics
        /// If `b_transposed.len() != n * k`.
        pub fn new_on(kernel: &str, b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            if kernel == backend() {
                PreparedB::new(b_transposed, n, k)
            } else {
                None
            }
        }

        /// The name of the kernel this weight was prepared for.
        pub fn kernel(&self) -> &'static str {
            backend()
        }
    }

    /// Number of int8 lanes in a 128-bit register — the block width we pack `B` in
    /// and the register-width gate (`k % 16 == 0`), matching the NEON/SSE path.
    const LANES: usize = 16;

    /// A weight matrix prepared into a SIMD-friendly int8 layout that we own.
    ///
    /// Logically the transposed weight `[n, k]` (row-major, `w[col*k + kk]`), the
    /// same orientation [`crate::ops::intgemm_affine`] consumes. The packed layout
    /// is simply the row-major `[n, k]` bytes with each row's `k` zero-padded up to
    /// a multiple of `LANES` — but since `PreparedB::new` only accepts `k % 16 == 0`
    /// there is no padding in practice, so a packed row is bit-identical to the
    /// logical row. Keeping the layout this transparent makes `read_row` a plain
    /// copy (the inverse we control, unlike gemmology's opaque tiling).
    pub struct PreparedB {
        /// Packed int8 weight, `n` rows of `k_padded` bytes each.
        packed: Vec<i8>,
        n: usize,
        k: usize,
        k_padded: usize,
    }

    impl PreparedB {
        /// Prepare a logical transposed int8 weight `[n, k]`. Returns `None` unless
        /// `k` is a multiple of the 16-lane int8 register width (so the caller keeps
        /// the scalar kernel). The transformer's `k = 384/1536` qualify.
        ///
        /// # Panics
        /// If `b_transposed.len() != n * k`.
        pub fn new(b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            assert_eq!(b_transposed.len(), n * k, "B length must be n * k");
            if k % LANES != 0 {
                return None;
            }
            // No padding needed once `k % 16 == 0`, so the pack is the identity copy;
            // the field is kept general so the layout note above holds if the gate
            // is ever relaxed.
            let k_padded = k;
            Some(PreparedB {
                packed: b_transposed.to_vec(),
                n,
                k,
                k_padded,
            })
        }

        /// `out[m, n] = unquant * (A[m,k] · W[k,n]) + bias[n]`, where `a` is the
        /// shifted uint8 activation `[m, k]` (row-major) and `bias` is the prepared
        /// bias of length `n`. Returns `[m, n]` row-major.
        ///
        /// # Panics
        /// If `a.len() != m * k` or `bias.len() != n`.
        pub fn matmul(&self, a: &[u8], m: usize, unquant: f32, bias: &[f32]) -> Vec<f32> {
            let mut out = Vec::new();
            self.matmul_into(a, m, unquant, bias, &mut out);
            out
        }

        /// [`matmul`] into a caller-owned buffer (resized to `[m, n]`), reused across
        /// calls to avoid a fresh allocation per GEMM.
        ///
        /// # Panics
        /// If `a.len() != m * k` or `bias.len() != n`.
        pub fn matmul_into(
            &self,
            a: &[u8],
            m: usize,
            unquant: f32,
            bias: &[f32],
            out: &mut Vec<f32>,
        ) {
            assert_eq!(a.len(), m * self.k, "A length must be m * k");
            assert_eq!(bias.len(), self.n, "bias length must be n");
            out.clear();
            out.resize(m * self.n, 0.0);
            // SAFETY: this build enabled `simd128` (the module cfg), so the wasm SIMD
            // instructions in `dot` are available. Slices are bounds-checked here and
            // `dot` reads exactly `k` bytes from each.
            for row in 0..m {
                let a_row = &a[row * self.k..(row + 1) * self.k];
                for col in 0..self.n {
                    let b_col = &self.packed[col * self.k_padded..col * self.k_padded + self.k];
                    let acc = unsafe { dot(a_row, b_col) };
                    out[row * self.n + col] = unquant * acc as f32 + bias[col];
                }
            }
        }

        /// Read logical row `id` of the prepared weight back into `out` (length `k`).
        /// Our pack is the identity copy (no tiling), so this is a plain slice copy —
        /// the inverse of `new`. Lets `lean-embed` serve embedding rows out of the
        /// one packed buffer.
        ///
        /// # Panics
        /// If `out.len() != k` or `id >= n`.
        pub fn read_row(&self, id: usize, out: &mut [i8]) {
            assert_eq!(out.len(), self.k, "out length must be k");
            assert!(id < self.n, "row id {id} out of range (n = {})", self.n);
            let base = id * self.k_padded;
            out.copy_from_slice(&self.packed[base..base + self.k]);
        }
    }

    /// Exact int8 dot product of a `u8` activation row and an `i8` weight column,
    /// both length `k` (a multiple of 16). Widens each 16-byte block to two
    /// `i16x8` halves — `a` zero-extended (it is unsigned, range 0..=254), `b`
    /// sign-extended — then multiplies-and-pairwise-adds with `i32x4.dot_i16x8_s`,
    /// whose four i32 lanes each hold `a0*b0 + a1*b1` formed at i32 precision. There
    /// is no int16 accumulator to saturate (unlike x86 `maddubs`), so the result is
    /// exactly `Σ a[i]*b[i]` — matching the scalar reference bit-for-bit.
    ///
    /// # Safety
    /// Requires the `simd128` target feature (guaranteed by the module cfg). `a`
    /// and `b` must both have length a multiple of 16.
    #[target_feature(enable = "simd128")]
    unsafe fn dot(a: &[u8], b: &[i8]) -> i32 {
        debug_assert_eq!(a.len(), b.len());
        debug_assert_eq!(a.len() % LANES, 0);
        let mut acc = i32x4_splat(0);
        let mut off = 0;
        while off < a.len() {
            // Load 16 bytes of each operand.
            let av = v128_load(a.as_ptr().add(off) as *const v128);
            let bv = v128_load(b.as_ptr().add(off) as *const v128);
            // Widen to i16x8: A is unsigned so zero-extend (values land in 0..=254,
            // well within the non-negative i16 range); B is signed so sign-extend.
            let a_lo = i16x8_extend_low_u8x16(av);
            let a_hi = i16x8_extend_high_u8x16(av);
            let b_lo = i16x8_extend_low_i8x16(bv);
            let b_hi = i16x8_extend_high_i8x16(bv);
            // Pairwise multiply-add straight into i32 lanes — no int16 intermediate,
            // so nothing to saturate; the accumulation is exact.
            acc = i32x4_add(acc, i32x4_dot_i16x8(a_lo, b_lo));
            acc = i32x4_add(acc, i32x4_dot_i16x8(a_hi, b_hi));
            off += LANES;
        }
        // Horizontal sum of the four i32 lanes.
        i32x4_extract_lane::<0>(acc)
            + i32x4_extract_lane::<1>(acc)
            + i32x4_extract_lane::<2>(acc)
            + i32x4_extract_lane::<3>(acc)
    }
}

/// Scalar-fallback stub: no accelerated kernel is live for this target (no wired
/// gemmology arch — i.e. not aarch64 or x86_64 — nor wasm32+simd128, or `portable`,
/// or no C++ compiler). [`PreparedB::new`] always returns `None`, so every caller
/// keeps the scalar [`crate::ops::intgemm_affine`] path; the compute methods exist
/// only to satisfy those call sites and are never reached.
#[cfg(all(
    not(gemmology_simd),
    not(all(target_arch = "wasm32", target_feature = "simd128"))
))]
mod imp {
    /// Always 0 — no SIMD weights are prepared without a kernel.
    pub fn prepared_bytes() -> usize {
        0
    }

    /// "scalar" — no SIMD kernel was compiled, so every GEMM uses
    /// [`crate::ops::intgemm_affine`]. A caller/CI check that requires a real SIMD
    /// backend asserts against this value (see tests/gemm_parity.rs).
    pub fn backend() -> &'static str {
        "scalar"
    }

    /// Always 0 — no SIMD kernel, so no intra-op GEMM pool.
    pub fn gemm_threads() -> usize {
        0
    }

    /// None: no SIMD kernel was compiled.
    pub fn available_kernels() -> Vec<&'static str> {
        Vec::new()
    }

    /// Stub mirror of the SIMD [`PreparedB`]; never constructed.
    pub struct PreparedB {
        _never: (),
    }

    impl PreparedB {
        /// Always `None` on a scalar build — the caller uses the scalar kernel.
        pub fn new(b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            debug_assert_eq!(b_transposed.len(), n * k, "B length must be n * k");
            None
        }

        /// Always `None` on a scalar build: there is no kernel to name.
        pub fn new_on(_kernel: &str, b_transposed: &[i8], n: usize, k: usize) -> Option<PreparedB> {
            debug_assert_eq!(b_transposed.len(), n * k, "B length must be n * k");
            None
        }

        pub fn kernel(&self) -> &'static str {
            unreachable!("scalar-fallback PreparedB is never constructed")
        }

        pub fn matmul(&self, _a: &[u8], _m: usize, _unquant: f32, _bias: &[f32]) -> Vec<f32> {
            unreachable!("scalar-fallback PreparedB is never constructed")
        }

        pub fn matmul_into(
            &self,
            _a: &[u8],
            _m: usize,
            _unquant: f32,
            _bias: &[f32],
            _out: &mut Vec<f32>,
        ) {
            unreachable!("scalar-fallback PreparedB is never constructed")
        }

        pub fn read_row(&self, _id: usize, _out: &mut [i8]) {
            unreachable!("scalar-fallback PreparedB is never constructed")
        }
    }
}

pub use imp::{available_kernels, backend, gemm_threads, prepared_bytes, PreparedB};
