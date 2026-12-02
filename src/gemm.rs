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
//! 2. **wasm SIMD** — a pure-Rust kernel (`core::arch::wasm32`), when the target
//!    is `wasm32` built with `+simd128` and gemmology is not live: on relaxed
//!    SIMD (`relaxed_dot_i8x16_i7x16`) when the build also enables
//!    `+relaxed-simd`, on SIMD128 (`dot_i16x8_s`) otherwise.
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

/// Pure-Rust wasm SIMD int8 kernel (`core::arch::wasm32`). A third `PreparedB`
/// twin of [`crate::ops::intgemm_affine`], reached only when gemmology's FFI
/// kernel is absent and the wasm32 target was built with `+simd128`. No C++, no
/// emscripten. Two builds of it, chosen at compile time:
/// - `+relaxed-simd`: `i32x4.relaxed_dot_i8x16_i7x16_add_s`, a 16-byte dot
///   product in one instruction (ARM `sdot`, x86 `pmaddubsw` + `pmaddwd`);
/// - `+simd128` only: `i32x4.dot_i16x8_s` on operands widened to i16.
///
/// Both are *exact*: every product is summed at i32 precision with no lane
/// that can saturate, so the result is bit for bit the scalar oracle's on any
/// input, like scalar / ARM usdot / x86 VNNI. Both compute a tile of output
/// cells at a time, so each load of a weight or an activation serves several
/// cells.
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

    /// The wasm SIMD kernel of this build is live. CI's `LINGOJET_REQUIRE_SIMD`
    /// gate asserts this is not `"scalar"`, and pins the name per build (see
    /// tests/gemm_parity.rs).
    pub fn backend() -> &'static str {
        if cfg!(target_feature = "relaxed-simd") {
            "wasm-relaxed-simd"
        } else {
            "wasm-simd128"
        }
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
            if !k.is_multiple_of(LANES) {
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
            let (n, k) = (self.n, self.k);
            // `k_padded == k` (see `new`): a packed row is the logical row.
            debug_assert_eq!(self.k_padded, k);
            SCRATCH.with_borrow_mut(|scratch| {
                let x = scratch.prepare(a, k);
                let w = &self.packed[..];
                let mut sums = [[0i32; COLS]; ROWS];
                let mut put = |row: usize,
                               col: usize,
                               rows: usize,
                               cols: usize,
                               sums: &[[i32; COLS]; ROWS]| {
                    for (r, line) in sums.iter().enumerate().take(rows) {
                        let base = (row + r) * n + col;
                        for (c, &sum) in line.iter().enumerate().take(cols) {
                            out[base + c] = unquant * sum as f32 + bias[col + c];
                        }
                    }
                };
                // Whole tiles, then the last rows and columns one at a time.
                // SAFETY (every `tile` call): this build enabled the module's SIMD
                // features (the module cfg), and each call names activation rows
                // and weight rows that exist: `row + R <= m`, `col + C <= n`, with
                // `x` holding `m` prepared rows and `w` holding `n` rows of `k`.
                let mut row = 0;
                while row + ROWS <= m {
                    let mut col = 0;
                    while col + COLS <= n {
                        unsafe { tile::<ROWS, COLS>(x, w, k, row, col, &mut sums) };
                        put(row, col, ROWS, COLS, &sums);
                        col += COLS;
                    }
                    for col in col..n {
                        unsafe { tile::<ROWS, 1>(x, w, k, row, col, &mut sums) };
                        put(row, col, ROWS, 1, &sums);
                    }
                    row += ROWS;
                }
                for row in row..m {
                    let mut col = 0;
                    while col + COLS <= n {
                        unsafe { tile::<1, COLS>(x, w, k, row, col, &mut sums) };
                        put(row, col, 1, COLS, &sums);
                        col += COLS;
                    }
                    for col in col..n {
                        unsafe { tile::<1, 1>(x, w, k, row, col, &mut sums) };
                        put(row, col, 1, 1, &sums);
                    }
                }
            });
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

    /// Activation scratch, reused across GEMMs: the activation rearranged once
    /// per GEMM for the tile (see `Scratch::prepare`).
    #[derive(Default)]
    struct Scratch {
        #[cfg(target_feature = "relaxed-simd")]
        split: Vec<u8>,
        #[cfg(not(target_feature = "relaxed-simd"))]
        wide: Vec<i16>,
    }

    std::thread_local! {
        static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::new(Scratch::default());
    }

    /// The sum of the four i32 lanes.
    #[inline(always)]
    fn lanes_sum(v: v128) -> i32 {
        i32x4_extract_lane::<0>(v)
            + i32x4_extract_lane::<1>(v)
            + i32x4_extract_lane::<2>(v)
            + i32x4_extract_lane::<3>(v)
    }

    // ---- relaxed SIMD ------------------------------------------------------
    //
    // `relaxed_dot_i8x16_i7x16_add(w, x, acc)` multiplies 16 signed bytes `w` by
    // 16 bytes `x`, adds the products in pairs, then in fours into `acc`. Its
    // result is only defined when every byte of `x` is in 0..=127 (an engine may
    // read `x` as signed or unsigned), so the activation byte `a` (0..=255) goes
    // in as two such bytes: `a = 2 * (a >> 1) + (a & 1)`. Every pair of products
    // then stays within ±32 512, inside an i16 lane even where the engine sums
    // pairs at i16 with saturation (x86 `pmaddubsw`): the sum is exact.

    /// Output rows and columns of one tile.
    #[cfg(target_feature = "relaxed-simd")]
    const ROWS: usize = 2;
    #[cfg(target_feature = "relaxed-simd")]
    const COLS: usize = 4;

    #[cfg(target_feature = "relaxed-simd")]
    impl Scratch {
        /// Activation row `r` of `k` bytes becomes `2k` bytes at `2k * r`: its
        /// `k` high halves (`a >> 1`), then its `k` low bits (`a & 1`).
        fn prepare(&mut self, a: &[u8], k: usize) -> &[u8] {
            self.split.clear();
            // `k == 0` (no inner dimension) leaves nothing to split: the sums are 0.
            if k == 0 {
                return &self.split;
            }
            for row in a.chunks_exact(k) {
                self.split.extend(row.iter().map(|&v| v >> 1));
                self.split.extend(row.iter().map(|&v| v & 1));
            }
            &self.split
        }
    }

    /// The `R x C` sums of the tile at (`row`, `col`) into `acc`: activation
    /// rows `row..row + R` (split, see `Scratch::prepare`) by weight rows
    /// `col..col + C`, over `k` (a multiple of 16).
    ///
    /// # Safety
    /// Requires `simd128` and `relaxed-simd` (the module cfg). `R <= ROWS`,
    /// `C <= COLS`, and `prepared` and `weights` hold those rows whole.
    #[cfg(target_feature = "relaxed-simd")]
    #[target_feature(enable = "simd128,relaxed-simd")]
    unsafe fn tile<const R: usize, const C: usize>(
        prepared: &[u8],
        weights: &[i8],
        k: usize,
        row: usize,
        col: usize,
        acc: &mut [[i32; COLS]; ROWS],
    ) {
        debug_assert!(R <= ROWS && C <= COLS && k.is_multiple_of(LANES));
        debug_assert!((row + R) * 2 * k <= prepared.len());
        debug_assert!((col + C) * k <= weights.len());
        let zero = i32x4_splat(0);
        let mut high = [[zero; C]; R];
        let mut low = [[zero; C]; R];
        let x = prepared.as_ptr();
        let w = weights.as_ptr();
        let mut off = 0;
        while off < k {
            let mut wv = [zero; C];
            for (c, v) in wv.iter_mut().enumerate() {
                // SAFETY: weight row `col + c < col + C` holds `k` bytes.
                *v = unsafe { v128_load(w.add((col + c) * k + off) as *const v128) };
            }
            for (r, (high, low)) in high.iter_mut().zip(low.iter_mut()).enumerate() {
                // SAFETY: split row `row + r` holds `2k` bytes.
                let base = unsafe { x.add((row + r) * 2 * k + off) };
                let hv = unsafe { v128_load(base as *const v128) };
                let lv = unsafe { v128_load(base.add(k) as *const v128) };
                for ((high, low), &w) in high.iter_mut().zip(low.iter_mut()).zip(&wv) {
                    *high = i32x4_relaxed_dot_i8x16_i7x16_add(w, hv, *high);
                    *low = i32x4_relaxed_dot_i8x16_i7x16_add(w, lv, *low);
                }
            }
            off += LANES;
        }
        for ((acc, high), low) in acc.iter_mut().zip(&high).zip(&low) {
            for ((acc, &high), &low) in acc.iter_mut().zip(high).zip(low) {
                *acc = 2 * lanes_sum(high) + lanes_sum(low);
            }
        }
    }

    // ---- SIMD128 -----------------------------------------------------------
    //
    // No byte dot product in SIMD128: both operands are widened to i16 and
    // multiplied with `dot_i16x8_s`, whose pairs are summed at i32 (no int16
    // accumulator to saturate). The activation is widened once per GEMM, each
    // weight block once per tile step and used by every row of the tile.

    /// Output rows and columns of one tile.
    #[cfg(not(target_feature = "relaxed-simd"))]
    const ROWS: usize = 4;
    #[cfg(not(target_feature = "relaxed-simd"))]
    const COLS: usize = 4;

    #[cfg(not(target_feature = "relaxed-simd"))]
    impl Scratch {
        /// The activation widened to i16 (it is unsigned, 0..=255): row `r` is
        /// `k` values at `k * r`.
        fn prepare(&mut self, a: &[u8], _k: usize) -> &[i16] {
            self.wide.clear();
            self.wide.extend(a.iter().map(|&v| i16::from(v)));
            &self.wide
        }
    }

    /// The `R x C` sums of the tile at (`row`, `col`) into `acc`: activation
    /// rows `row..row + R` (widened, see `Scratch::prepare`) by weight rows
    /// `col..col + C`, over `k` (a multiple of 16).
    ///
    /// # Safety
    /// Requires `simd128` (the module cfg). `R <= ROWS`, `C <= COLS`, and
    /// `prepared` and `weights` hold those rows whole.
    #[cfg(not(target_feature = "relaxed-simd"))]
    #[target_feature(enable = "simd128")]
    unsafe fn tile<const R: usize, const C: usize>(
        prepared: &[i16],
        weights: &[i8],
        k: usize,
        row: usize,
        col: usize,
        acc: &mut [[i32; COLS]; ROWS],
    ) {
        debug_assert!(R <= ROWS && C <= COLS && k.is_multiple_of(LANES));
        debug_assert!((row + R) * k <= prepared.len());
        debug_assert!((col + C) * k <= weights.len());
        let zero = i32x4_splat(0);
        let mut sums = [[zero; C]; R];
        let x = prepared.as_ptr();
        let w = weights.as_ptr();
        let mut off = 0;
        while off < k {
            let mut w_low = [zero; C];
            let mut w_high = [zero; C];
            for (c, (w_low, w_high)) in w_low.iter_mut().zip(w_high.iter_mut()).enumerate() {
                // SAFETY: weight row `col + c < col + C` holds `k` bytes.
                let v = unsafe { v128_load(w.add((col + c) * k + off) as *const v128) };
                *w_low = i16x8_extend_low_i8x16(v);
                *w_high = i16x8_extend_high_i8x16(v);
            }
            for (r, line) in sums.iter_mut().enumerate() {
                // SAFETY: widened row `row + r` holds `k` values.
                let base = unsafe { x.add((row + r) * k + off) };
                let x_low = unsafe { v128_load(base as *const v128) };
                let x_high = unsafe { v128_load(base.add(8) as *const v128) };
                for ((sum, &w_low), &w_high) in line.iter_mut().zip(&w_low).zip(&w_high) {
                    *sum = i32x4_add(
                        *sum,
                        i32x4_add(
                            i32x4_dot_i16x8(x_low, w_low),
                            i32x4_dot_i16x8(x_high, w_high),
                        ),
                    );
                }
            }
            off += LANES;
        }
        for (acc, line) in acc.iter_mut().zip(&sums) {
            for (acc, &sum) in acc.iter_mut().zip(line) {
                *acc = lanes_sum(sum);
            }
        }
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
