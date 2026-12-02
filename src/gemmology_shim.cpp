// Thin C-ABI shim over the vendored gemmology int8 kernels (the ones the
// marian-fork and Firefox use). It exposes exactly the operations Lingojet needs
// for the shifted int8 affine (`int8shiftAlphaAll`):
//
//   1. prepare_b  — one-time transform of a logical transposed int8 weight
//      [n, k] (row-major, w[n*k + kk]) into gemmology's register-blocked layout.
//      Returns an opaque handle owning aligned memory.
//   2. multiply   — out[m,n] = unquant * (A[m,k] . W[k,n]) + bias[n], where A is
//      the shifted uint8 activation and `bias` is the *prepared* bias (the caller
//      folds in the +127 shift correction, matching marian).
//
// build.rs compiles this file once per instruction set (KERNEL VARIANTS below),
// each time with that set's compiler flags and a distinct suffix on every
// exported symbol, and the Rust side (src/gemm.rs) picks the best one the CPU
// runs, once, at startup.
//
// Numerics follow the scalar `ops::intgemm_affine`: the callback does
// `float(acc)*unquant + bias`, the same formula. The integer accumulation is
// exact on every kernel: Lingojet's own kernels on ARM, SSSE3 and AVX2 (where
// gemmology's maddubs would saturate an int16 lane, as Firefox does on those
// CPUs), gemmology's on VNNI.
// `tests/gemm_parity.rs` checks each compiled kernel against the scalar one,
// which is itself validated against the marian oracle.
//
// gemmology requires k to be a multiple of the int8 register width (16 on ARM
// and SSSE3, 32 on AVX2, 64 on AVX-512) and rows padded to a multiple of 8
// columns, with aligned operands. This shim owns all aligned, zero-padded
// scratch buffers so the Rust side can pass plain, unaligned slices. If k is not
// a multiple of the register width, prepare_b returns null and the caller falls
// back to the scalar path.

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <type_traits>
#if defined(_WIN32)
#include <malloc.h>
#endif

#include "gemmology.h"

#ifndef LINGOJET_SUFFIX
#error "lingojet: build.rs must define LINGOJET_SUFFIX"
#endif
#if defined(LINGOJET_GEMM_DOTPROD)
#define LINGOJET_ARCH lingojet_dotprod
#define LINGOJET_ARCH_NAME "dotprod+neon64"
#elif defined(LINGOJET_GEMM_NEON)
#define LINGOJET_ARCH lingojet_neon
#define LINGOJET_ARCH_NAME "arm64+neon"
#endif

// KERNEL VARIANTS. build.rs defines exactly one LINGOJET_GEMM_* and the matching
// LINGOJET_SUFFIX per compilation:
//   I8MM      aarch64 with i8mm (Apple M2 and later, A15 and later, recent
//             Android): gemmology's usdot kernel. Exact.
//   DOTPROD   aarch64 with dotprod (Apple M1, A13, A14, most Android since
//             2019): the sdot kernel below, on the NEON layout. Exact.
//   NEON      any aarch64: gemmology's NEON kernel (widening multiplies). Exact.
//   NEON32    32-bit ARM with NEON (every armeabi-v7a Android device): the
//             widening kernel below, one row at a time (16 NEON registers
//             instead of 32). Exact.
//   AVX512VNNI, AVXVNNI  x86_64 with VNNI: gemmology's vpdpbusd kernels. Exact.
//   AVX2, SSSE3          x86_64: the widening kernel below. Exact.
#if defined(LINGOJET_GEMM_DOTPROD) || defined(LINGOJET_GEMM_NEON)
// The dotprod and NEON variants both use gemmology's NEON code, compiled with
// different flags. Each gets its own arch type, derived from neon64 the way
// xsimd declares i8mm<neon64>, so that their template instantiations have
// distinct names: a linker could otherwise keep one variant's copy of a shared
// instantiation for both, and run dotprod code on a CPU without it.
namespace xsimd {
struct LINGOJET_ARCH : neon64 {
  static constexpr bool supported() noexcept { return XSIMD_WITH_NEON64; }
  static constexpr bool available() noexcept { return true; }
  static constexpr char const *name() noexcept { return LINGOJET_ARCH_NAME; }
};
namespace types {
XSIMD_DECLARE_SIMD_REGISTER_ALIAS(LINGOJET_ARCH, neon64);
template <class T>
struct get_bool_simd_register<T, LINGOJET_ARCH>
    : detail::neon_bool_simd_register<T, LINGOJET_ARCH> {};
}  // namespace types
}  // namespace xsimd
#endif

#if defined(LINGOJET_GEMM_I8MM)
using Arch = xsimd::i8mm<xsimd::neon64>;
#elif defined(LINGOJET_GEMM_DOTPROD) || defined(LINGOJET_GEMM_NEON)
using Arch = xsimd::LINGOJET_ARCH;
#elif defined(LINGOJET_GEMM_NEON32)
using Arch = xsimd::neon;
#elif defined(LINGOJET_GEMM_AVX512VNNI)
using Arch = xsimd::avx512vnni<xsimd::avx512bw>;
#elif defined(LINGOJET_GEMM_AVXVNNI)
using Arch = xsimd::avxvnni;
#elif defined(LINGOJET_GEMM_AVX2)
using Arch = xsimd::avx2;
#elif defined(LINGOJET_GEMM_SSSE3)
using Arch = xsimd::ssse3;
#else
#error "lingojet: build.rs must define one LINGOJET_GEMM_* kernel variant"
#endif


#define LJ_CAT2(a, b) a##b
#define LJ_CAT(a, b) LJ_CAT2(a, b)
#define LJ_FN(name) LJ_CAT(name, LINGOJET_SUFFIX)

// On ARM the multiply is Lingojet's own kernel (arm_rows below) on gemmology's
// layout: it computes several rows of A per loaded weight register, which
// gemmology's one-row loop does not.
#if defined(LINGOJET_GEMM_I8MM) || defined(LINGOJET_GEMM_DOTPROD) || \
    defined(LINGOJET_GEMM_NEON) || defined(LINGOJET_GEMM_NEON32)
#define LINGOJET_ARM_KERNEL
#include <arm_neon.h>
#endif
#if defined(LINGOJET_GEMM_DOTPROD) && !defined(__ARM_FEATURE_DOTPROD)
#error "lingojet: the dotprod kernel must be compiled with +dotprod"
#endif
#if defined(LINGOJET_GEMM_I8MM) && !defined(__ARM_FEATURE_MATMUL_INT8)
#error "lingojet: the i8mm kernel must be compiled with +i8mm"
#endif
// The signed kernels (sdot, NEON's signed widening multiply) need the weight
// column sums: see arm_rows.
#if defined(LINGOJET_GEMM_DOTPROD) || defined(LINGOJET_GEMM_NEON) || \
    defined(LINGOJET_GEMM_NEON32)
#define LINGOJET_COLUMN_SUMS
#endif

// On SSSE3 and AVX2 too the multiply is Lingojet's own kernel (x86_rows below):
// gemmology's maddubs sums two products in a saturating int16 lane, which can
// change a translation; this one widens both operands to int16 first, so every
// sum is exact. The VNNI kernels are exact already and stay gemmology's.
#if defined(LINGOJET_GEMM_AVX2) || defined(LINGOJET_GEMM_SSSE3)
#define LINGOJET_X86_KERNEL
#include <immintrin.h>
#endif

#ifdef LINGOJET_GEMM_THREADS
// The shared pool (src/gemm_pool.cpp), reached through its C ABI.
extern "C" size_t lingojet_gemm_pool_size();
extern "C" void lingojet_gemm_pool_run(size_t start, size_t end, size_t stride,
                                       void (*job)(void *, size_t), void *ctx);
#endif

namespace {

// Retained bytes of prepared-B weight buffers (the persistent C++ allocations
// invisible to dhat, which only sees the Rust heap). Reported for memory
// accounting.
std::atomic<size_t> g_prepared_bytes{0};

// gemmology packs 8 output columns per group (kColStride, constant across arches)
// and blocks the inner dimension by one int8 SIMD register. kRegElems is that
// register's width in int8 lanes, the same `batch8::size` gemmology's
// PrepareBQuantizedTransposed uses (16 for ARM and SSSE3, 32 for AVX2, 64 for
// AVX-512), so deriving it from Arch keeps the pad/stride/read-row logic correct
// per target.
constexpr size_t kColStride = 8;
constexpr size_t kRegElems = xsimd::batch<int8_t, Arch>::size;

inline size_t round_up(size_t x, size_t m) { return (x + m - 1) / m * m; }

// Aligned allocation sized for SIMD stores, freed with aligned_free. The size
// is rounded up to the alignment; a zero request still gets a block.
// posix_memalign rather than std::aligned_alloc: Android only has the latter
// from API 28, and Microsoft's C library has neither. Out of memory aborts,
// as Rust's own allocator does, rather than handing a null block to the
// memset and memcpy that follow.
inline void *aligned(size_t bytes) {
  size_t n = round_up(bytes ? bytes : 1, 64);
#if defined(_WIN32)
  void *block = _aligned_malloc(n, 64);
#else
  void *block = nullptr;
  if (posix_memalign(&block, 64, n) != 0) block = nullptr;
#endif
  if (!block) std::abort();
  return block;
}

inline void aligned_free(void *block) {
#if defined(_WIN32)
  _aligned_free(block);
#else
  std::free(block);
#endif
}

struct PreparedB {
  int8_t *data;  // register-blocked, aligned; logically [n_pad, k]
  size_t n;      // logical output columns
  size_t n_pad;  // padded up to a multiple of kColStride (8)
  size_t k;      // inner dimension (a multiple of kRegElems)
#if defined(LINGOJET_COLUMN_SUMS)
  // 128 * (sum of column j's weights), per padded column: the exact integer
  // correction of the signed kernels (see arm_rows).
  int32_t *col_sum128;
#endif
};

#ifdef LINGOJET_GEMM_THREADS
// gemmology's ExecutionEngine concept, served by the shared pool: runs `f(i)`
// for i in [start, end) step `stride` across the pool's cores.
struct PoolEngine {
  template <class F>
  void operator()(size_t start, size_t end, size_t stride, F &&f) {
    using Fn = std::remove_const_t<std::remove_reference_t<F>>;
    lingojet_gemm_pool_run(
        start, end, stride,
        [](void *ctx, size_t i) { (*static_cast<Fn *>(ctx))(i); },
        const_cast<Fn *>(&f));
  }
};

// Parallelize a matmul only when it is big enough that splitting its columns
// beats the dispatch overhead: below this many multiply-accumulates
// (A_rows*width*B_cols) the sequential kernel wins. Tuned so the full-vocab
// output projection and the encoder's layers (large row counts) thread while the
// decoder's tiny per-token matmuls stay sequential.
constexpr size_t kParallelMinWork = size_t{1} << 22;  // ~4.2M MACs
#endif

#if defined(LINGOJET_ARM_KERNEL)
// The 8 int32 column totals of `sums` (four lanes each, summed whole), reduced
// the way gemmology's NEON Pack0123 does.
#if !defined(__aarch64__)
// 32-bit ARM has no vpaddq_s32: the same pairwise sums, a half at a time.
inline int32x4_t vpaddq_s32(int32x4_t a, int32x4_t b) {
  return vcombine_s32(vpadd_s32(vget_low_s32(a), vget_high_s32(a)),
                      vpadd_s32(vget_low_s32(b), vget_high_s32(b)));
}
#endif
inline void reduce8(const int32x4_t *s, int32x4_t &lo, int32x4_t &hi) {
  lo = vpaddq_s32(vpaddq_s32(s[0], s[1]), vpaddq_s32(s[2], s[3]));
  hi = vpaddq_s32(vpaddq_s32(s[4], s[5]), vpaddq_s32(s[6], s[7]));
}

// float(acc) * unquant + bias, as two separate operations (no fused
// multiply-add), the scalar kernel's formula. `corr` is the integer correction
// of the signed kernels, null for usdot.
inline void finish8(int32x4_t lo, int32x4_t hi, const int32_t *corr, float unquant,
                    const float *bias, float *out) {
  const float32x4_t q = vdupq_n_f32(unquant);
  if (corr) {
    lo = vaddq_s32(lo, vld1q_s32(corr));
    hi = vaddq_s32(hi, vld1q_s32(corr + 4));
  }
  vst1q_f32(out, vaddq_f32(vmulq_f32(vcvtq_f32_s32(lo), q), vld1q_f32(bias)));
  vst1q_f32(out + 4, vaddq_f32(vmulq_f32(vcvtq_f32_s32(hi), q), vld1q_f32(bias + 4)));
}

// One 16-byte slice of a row of A, ready for the kernel's instruction, and the
// accumulation of its products with 16 weights of one column into `s`.
//
// usdot (i8mm) multiplies unsigned by signed, as A (the shifted activation,
// 0..255) times W needs. sdot (dotprod) and NEON's widening multiply are signed
// by signed: they take a - 128 = a XOR 0x80 as a signed byte, and since
// sum(a*w) = sum((a - 128)*w) + 128*sum(w), the second term, which depends on
// the column only, is computed once when the weight is prepared and added in
// int32 before the conversion to float. Every kernel thus gets the exact integer
// sum, as the scalar one does. On NEON, a product of two signed bytes fits in
// int16 (at most 16384) and is widened to int32 before any sum, so nothing
// saturates.
#if defined(LINGOJET_GEMM_I8MM)
using AVec = uint8x16_t;
inline AVec load_a(const uint8_t *p) { return vld1q_u8(p); }
inline int32x4_t accumulate(int32x4_t s, AVec x, int8x16_t w) {
  return vusdotq_s32(s, x, w);
}
#else
using AVec = int8x16_t;
inline AVec load_a(const uint8_t *p) {
  return vreinterpretq_s8_u8(veorq_u8(vld1q_u8(p), vdupq_n_u8(0x80)));
}
#if defined(LINGOJET_GEMM_DOTPROD)
inline int32x4_t accumulate(int32x4_t s, AVec x, int8x16_t w) {
  return vdotq_s32(s, x, w);
}
#else
inline int32x4_t accumulate(int32x4_t s, AVec x, int8x16_t w) {
  s = vpadalq_s16(s, vmull_s8(vget_low_s8(x), vget_low_s8(w)));
  return vpadalq_s16(s, vmull_s8(vget_high_s8(x), vget_high_s8(w)));
}
#endif
#endif

// Rows r..r+R of A against one group of 8 output columns (starting at g): each
// weight register is loaded once and serves the R rows.
template <size_t R>
inline void arm_block(const uint8_t *A, size_t r, const PreparedB *h, size_t g,
                      const int32_t *corr, float unquant, const float *bias,
                      float *out) {
  const size_t k = h->k, n_pad = h->n_pad, kblocks = k / 16;
  const int8_t *Bg = h->data + g * k;  // the group's registers, k-block major
  int32x4_t s[R][8];
  for (size_t i = 0; i < R; ++i)
    for (size_t c = 0; c < 8; ++c) s[i][c] = vdupq_n_s32(0);
  for (size_t kb = 0; kb < kblocks; ++kb) {
    AVec x[R];
    for (size_t i = 0; i < R; ++i) x[i] = load_a(A + (r + i) * k + 16 * kb);
    const int8_t *b = Bg + kb * 16 * kColStride;
    for (size_t c = 0; c < 8; ++c) {
      const int8x16_t w = vld1q_s8(b + 16 * c);
      for (size_t i = 0; i < R; ++i) s[i][c] = accumulate(s[i][c], x[i], w);
    }
  }
  for (size_t i = 0; i < R; ++i) {
    int32x4_t lo, hi;
    reduce8(s[i], lo, hi);
    finish8(lo, hi, corr, unquant, bias + g, out + (r + i) * n_pad + g);
  }
}

// Every row of A against the group of 8 output columns starting at g, three
// rows at a time (3 x 8 accumulators, 3 slices of A and a weight register fit
// the 32 NEON registers of aarch64), then the remainder. 32-bit ARM has 16:
// one row at a time (8 accumulators, a slice of A, a weight register).
void arm_rows(const uint8_t *A, const PreparedB *h, size_t m, size_t g,
              float unquant, const float *bias, float *out) {
#if defined(LINGOJET_COLUMN_SUMS)
  const int32_t *corr = h->col_sum128 + g;
#else
  const int32_t *corr = nullptr;
#endif
#if defined(__aarch64__)
  size_t r = 0;
  for (; r + 3 <= m; r += 3) arm_block<3>(A, r, h, g, corr, unquant, bias, out);
  if (m - r == 2) arm_block<2>(A, r, h, g, corr, unquant, bias, out);
  if (m - r == 1) arm_block<1>(A, r, h, g, corr, unquant, bias, out);
#else
  for (size_t r = 0; r < m; ++r) arm_block<1>(A, r, h, g, corr, unquant, bias, out);
#endif
}
#endif

#if defined(LINGOJET_X86_KERNEL)
// The int8 register of the variant: 32 bytes on AVX2, 16 on SSSE3, the width
// gemmology's layout blocks the inner dimension by.
#if defined(LINGOJET_GEMM_AVX2)
using V = __m256i;
constexpr size_t kLanes = 32;
inline V load(const int8_t *p) { return _mm256_loadu_si256(reinterpret_cast<const V *>(p)); }
inline V load(const uint8_t *p) { return _mm256_loadu_si256(reinterpret_cast<const V *>(p)); }
// 32 unsigned bytes as two registers of 16 int16 (zero-extended).
inline void widen_unsigned(V x, V &lo, V &hi) {
  lo = _mm256_cvtepu8_epi16(_mm256_castsi256_si128(x));
  hi = _mm256_cvtepu8_epi16(_mm256_extracti128_si256(x, 1));
}
// 32 signed bytes as two registers of 16 int16 (sign-extended).
inline void widen_signed(V x, V &lo, V &hi) {
  lo = _mm256_cvtepi8_epi16(_mm256_castsi256_si128(x));
  hi = _mm256_cvtepi8_epi16(_mm256_extracti128_si256(x, 1));
}
inline V madd(V a, V b) { return _mm256_madd_epi16(a, b); }
inline V add(V a, V b) { return _mm256_add_epi32(a, b); }
inline V zero() { return _mm256_setzero_si256(); }
inline int32_t total(V v) {
  __m128i s = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
  s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0x4E));
  s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0xB1));
  return _mm_cvtsi128_si32(s);
}
#else
using V = __m128i;
constexpr size_t kLanes = 16;
inline V load(const int8_t *p) { return _mm_loadu_si128(reinterpret_cast<const V *>(p)); }
inline V load(const uint8_t *p) { return _mm_loadu_si128(reinterpret_cast<const V *>(p)); }
inline void widen_unsigned(V x, V &lo, V &hi) {
  lo = _mm_unpacklo_epi8(x, _mm_setzero_si128());
  hi = _mm_unpackhi_epi8(x, _mm_setzero_si128());
}
inline void widen_signed(V x, V &lo, V &hi) {
  const V sign = _mm_cmpgt_epi8(_mm_setzero_si128(), x);
  lo = _mm_unpacklo_epi8(x, sign);
  hi = _mm_unpackhi_epi8(x, sign);
}
inline V madd(V a, V b) { return _mm_madd_epi16(a, b); }
inline V add(V a, V b) { return _mm_add_epi32(a, b); }
inline V zero() { return _mm_setzero_si128(); }
inline int32_t total(V v) {
  V s = _mm_add_epi32(v, _mm_shuffle_epi32(v, 0x4E));
  s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0xB1));
  return _mm_cvtsi128_si32(s);
}
#endif
static_assert(kLanes == kRegElems, "the kernel reads gemmology's register blocks");

// Rows r..r+R of A against 4 output columns (g + c0 .. g + c0 + 3): each
// widened weight serves the R rows. A product of an unsigned and a signed byte
// widened to int16 is at most 32640 in size, and madd adds two of them into
// int32, so nothing saturates: the sums are the scalar kernel's. Four columns
// at a time keep the accumulators, the widened rows and the widened weight in
// the 16 vector registers.
template <size_t R>
inline void x86_block(const uint8_t *A, size_t r, const PreparedB *h, size_t g,
                      size_t c0, float unquant, const float *bias, float *out) {
  const size_t k = h->k, n_pad = h->n_pad, kblocks = k / kLanes;
  const int8_t *Bg = h->data + g * k;  // the group's registers, k-block major
  V s[R][4];
  for (size_t i = 0; i < R; ++i)
    for (size_t c = 0; c < 4; ++c) s[i][c] = zero();
  for (size_t kb = 0; kb < kblocks; ++kb) {
    V alo[R], ahi[R];
    for (size_t i = 0; i < R; ++i)
      widen_unsigned(load(A + (r + i) * k + kLanes * kb), alo[i], ahi[i]);
    const int8_t *b = Bg + kb * kLanes * kColStride;
    for (size_t c = 0; c < 4; ++c) {
      V wlo, whi;
      widen_signed(load(b + kLanes * (c0 + c)), wlo, whi);
      for (size_t i = 0; i < R; ++i)
        s[i][c] = add(s[i][c], add(madd(alo[i], wlo), madd(ahi[i], whi)));
    }
  }
  for (size_t i = 0; i < R; ++i) {
    for (size_t c = 0; c < 4; ++c) {
      const size_t j = g + c0 + c;
      // float(acc) * unquant + bias, two statements: no fused multiply-add.
      const float scaled = static_cast<float>(total(s[i][c])) * unquant;
      out[(r + i) * n_pad + j] = scaled + bias[j];
    }
  }
}

// Every row of A against the group of 8 output columns starting at g, two rows
// at a time, then the remainder.
void x86_rows(const uint8_t *A, const PreparedB *h, size_t m, size_t g,
              float unquant, const float *bias, float *out) {
  for (size_t c0 = 0; c0 < kColStride; c0 += 4) {
    size_t r = 0;
    for (; r + 2 <= m; r += 2) x86_block<2>(A, r, h, g, c0, unquant, bias, out);
    if (r < m) x86_block<1>(A, r, h, g, c0, unquant, bias, out);
  }
}
#endif

}  // namespace

extern "C" {

// Prepare a logical transposed int8 weight [n, k] (w[col*k + kk]) into
// gemmology's layout. Returns null if k is not a multiple of the register width.
void *LJ_FN(gemmology_prepare_b)(const int8_t *b_transposed, size_t n, size_t k) {
  if (k % kRegElems != 0) return nullptr;
  const size_t n_pad = round_up(n, kColStride);

  // PrepareBQuantizedTransposed does aligned loads and needs rows % 8 == 0, so
  // stage the weight in an aligned, zero-padded [n_pad, k] buffer first.
  int8_t *src = static_cast<int8_t *>(aligned(n_pad * k));
  std::memset(src, 0, round_up(n_pad * k, 64));
  std::memcpy(src, b_transposed, n * k);

  int8_t *packed = static_cast<int8_t *>(aligned(n_pad * k));
  gemmology::PrepareBQuantizedTransposed<Arch>(src, packed, /*cols=*/k,
                                               /*rows=*/n_pad);

  PreparedB *h = new PreparedB{};
  h->data = packed;
  h->n = n;
  h->n_pad = n_pad;
  h->k = k;
  size_t bytes = n_pad * k;
#if defined(LINGOJET_COLUMN_SUMS)
  h->col_sum128 = static_cast<int32_t *>(aligned(n_pad * sizeof(int32_t)));
  for (size_t j = 0; j < n_pad; ++j) {
    int32_t sum = 0;
    for (size_t kk = 0; kk < k; ++kk) sum += src[j * k + kk];
    h->col_sum128[j] = 128 * sum;
  }
  bytes += n_pad * sizeof(int32_t);
#endif
  aligned_free(src);

  g_prepared_bytes.fetch_add(bytes, std::memory_order_relaxed);
  return h;
}

void LJ_FN(gemmology_free_b)(void *handle) {
  if (!handle) return;
  PreparedB *h = static_cast<PreparedB *>(handle);
  size_t bytes = h->n_pad * h->k;
#if defined(LINGOJET_COLUMN_SUMS)
  bytes += h->n_pad * sizeof(int32_t);
  aligned_free(h->col_sum128);
#endif
  g_prepared_bytes.fetch_sub(bytes, std::memory_order_relaxed);
  aligned_free(h->data);
  delete h;
}

// Total retained bytes of this kernel's prepared-B weight buffers.
size_t LJ_FN(gemmology_prepared_bytes)() {
  return g_prepared_bytes.load(std::memory_order_relaxed);
}

// Number of cores the intra-op GEMM pool will use (feature `gemm-threads` +
// LINGOJET_GEMM_THREADS). 1 means the pool is inert (sequential); 0 means the
// feature wasn't compiled in.
size_t LJ_FN(gemmology_gemm_threads)() {
#ifdef LINGOJET_GEMM_THREADS
  return lingojet_gemm_pool_size();
#else
  return 0;
#endif
}

// The kernel's name ("i8mm+neon64", "dotprod+neon64", "avx2", ...), from the
// arch actually instantiated above, so the Rust side (and CI) can prove which
// SIMD kernel is live. Returns a static string; never null.
const char *LJ_FN(gemmology_backend_name)() { return Arch::name(); }

// Read logical row `id` (0 <= id < n) of the packed weight back into `out`
// (length k), inverting PrepareBQuantizedTransposed. That pack is a pure
// register-blocked reshuffle (no arithmetic, no interleave): the register holding
// row `id`, channel-block `cb` sits at index
//   reg = ((id / kColStride) * (k / kRegElems) + cb) * kColStride + (id % kColStride)
// and each register is kRegElems contiguous channels, so a row is k/kRegElems
// contiguous kRegElems-byte copies. Lets the caller drop the raw int8 copy and
// serve embedding lookups out of this one packed buffer.
void LJ_FN(gemmology_read_row)(const void *handle, size_t id, int8_t *out) {
  const PreparedB *h = static_cast<const PreparedB *>(handle);
  const size_t kblocks = h->k / kRegElems;
  const size_t row_block = id / kColStride;
  const size_t row_in = id % kColStride;
  for (size_t cb = 0; cb < kblocks; ++cb) {
    const size_t reg = (row_block * kblocks + cb) * kColStride + row_in;
    std::memcpy(out + cb * kRegElems, h->data + reg * kRegElems, kRegElems);
  }
}

// out[m, n] = unquant * (A[m,k] . W[k,n]) + bias[n]. `a` is shifted uint8 [m,k]
// (row-major), `bias` is the prepared bias of length n, `out` is [m, n]
// row-major. All caller buffers may be unaligned; the shim stages aligned
// copies as gemmology requires aligned SIMD access.
void LJ_FN(gemmology_multiply)(void *handle, const uint8_t *a, size_t m, float unquant,
                               const float *bias, float *out) {
  const PreparedB *h = static_cast<const PreparedB *>(handle);
  const size_t k = h->k, n = h->n, n_pad = h->n_pad;

  // Aligned scratch, allocated per call and freed at the end. (A persistent
  // per-weight or shared cache was tried and *raised* settled RSS: the retained
  // peak-sized buffers sit on top of the allocator's working set.)
  uint8_t *a_al = static_cast<uint8_t *>(aligned(m * k));
  std::memcpy(a_al, a, m * k);

  float *bias_al = static_cast<float *>(aligned(n_pad * sizeof(float)));
  std::memcpy(bias_al, bias, n * sizeof(float));
  for (size_t j = n; j < n_pad; ++j) bias_al[j] = 0.0f;  // pad tail (<8 cols)

  float *out_al = static_cast<float *>(aligned(m * n_pad * sizeof(float)));

#if defined(LINGOJET_ARM_KERNEL) || defined(LINGOJET_X86_KERNEL)
#if defined(LINGOJET_ARM_KERNEL)
  auto group = [&](size_t g) { arm_rows(a_al, h, m, g, unquant, bias_al, out_al); };
#else
  auto group = [&](size_t g) { x86_rows(a_al, h, m, g, unquant, bias_al, out_al); };
#endif
#ifdef LINGOJET_GEMM_THREADS
  if (lingojet_gemm_pool_size() > 1 && m * k * n_pad >= kParallelMinWork) {
    PoolEngine{}(0, n_pad, kColStride, group);
  } else {
    for (size_t g = 0; g < n_pad; g += kColStride) group(g);
  }
#else
  for (size_t g = 0; g < n_pad; g += kColStride) group(g);
#endif
#else
  auto callback =
      gemmology::callbacks::UnquantizeAndAddBiasAndWrite(unquant, bias_al, out_al);
#ifdef LINGOJET_GEMM_THREADS
  // Route only the large matmuls through the pool. The column split is
  // bit-identical to the sequential kernel (disjoint output columns, same
  // integer accumulation), so this never moves a logit.
  if (lingojet_gemm_pool_size() > 1 && m * k * n_pad >= kParallelMinWork) {
    PoolEngine pool;
    gemmology::Shift::Multiply<Arch>(a_al, h->data, m, k, n_pad, callback, pool);
  } else {
    gemmology::Shift::Multiply<Arch>(a_al, h->data, m, k, n_pad, callback);
  }
#else
  gemmology::Shift::Multiply<Arch>(a_al, h->data, m, k, n_pad, callback);
#endif
#endif

  // Copy the valid [m, :n] region back into the caller's tight [m, n] buffer.
  for (size_t r = 0; r < m; ++r)
    std::memcpy(out + r * n, out_al + r * n_pad, n * sizeof(float));

  aligned_free(a_al);
  aligned_free(bias_al);
  aligned_free(out_al);
}

}  // extern "C"
