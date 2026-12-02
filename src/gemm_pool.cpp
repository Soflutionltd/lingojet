// Intra-op GEMM parallelism (feature `gemm-threads`): one persistent thread pool
// shared by every compiled kernel (see gemmology_shim.cpp).
//
// It lives in its own translation unit, built with the baseline instruction set:
// the kernels are each compiled with their own `-m`/`-march` flags, and code they
// shared (std::function, std::vector, ...) could be linked from the copy built for
// the widest instruction set and then run on a CPU without it. The kernels reach
// the pool only through the C ABI below, with a plain function pointer.
//
// Each call runs `job(ctx, i)` for i in [start, end) step `stride` across the
// pool, blocking until all are done. gemmology's int8 `Multiply` drives it over
// the output-column groups (stride 8), so the columns of one matmul are computed
// on separate cores: every worker reads the same weight and activation and writes
// disjoint output columns, so the result is bit-identical to the sequential
// kernel.
//
// The workers are created once and parked on a condition variable between calls
// (unlike gemmology's shipped StdThreadExecutionEngine, which spawns and joins a
// fresh set of threads on every call, far too costly at the decoder's per-token
// cadence). The size comes from LINGOJET_GEMM_THREADS (env) and defaults to 1, so
// the pool is inert until explicitly asked for cores: merely compiling the
// feature changes nothing at runtime.

#include <condition_variable>
#include <cstddef>
#include <cstdlib>
#include <mutex>
#include <thread>
#include <vector>

namespace {

using Job = void (*)(void *, size_t);

class GemmPool {
 public:
  static GemmPool &instance() {
    static GemmPool pool;
    return pool;
  }

  size_t size() const { return nthreads_; }

  void run(size_t start, size_t end, size_t stride, Job job, void *ctx) {
    if (end <= start) return;
    const size_t iters = (end - start + stride - 1) / stride;
    const size_t nt = iters < nthreads_ ? iters : nthreads_;
    if (nt <= 1) {  // too little work to farm out: run inline.
      for (size_t i = start; i < end; i += stride) job(ctx, i);
      return;
    }
    // One job at a time: the pool holds a single job, and an Engine shared
    // across threads (feature `threads`) calls in from several at once.
    std::lock_guard<std::mutex> one_job(call_mtx_);
    {
      std::unique_lock<std::mutex> lk(mtx_);
      job_ = job;
      ctx_ = ctx;
      start_ = start;
      stride_ = stride;
      iters_ = iters;
      chunk_ = (iters + nt - 1) / nt;  // iterations per worker
      ntasks_ = nt;
      remaining_ = nt - 1;  // workers 1..nt-1; the caller runs stripe 0
      ++generation_;
      cv_work_.notify_all();
    }
    run_stripe(0);  // the caller takes part
    std::unique_lock<std::mutex> lk(mtx_);
    cv_done_.wait(lk, [&] { return remaining_ == 0; });
    job_ = nullptr;
  }

 private:
  GemmPool() {
    const char *env = std::getenv("LINGOJET_GEMM_THREADS");
    long n = env ? std::strtol(env, nullptr, 10) : 1;
    if (n < 1) n = 1;
    nthreads_ = static_cast<size_t>(n);
    for (size_t w = 1; w < nthreads_; ++w)
      workers_.emplace_back([this, w] { worker_loop(w); });
  }

  ~GemmPool() {
    {
      std::unique_lock<std::mutex> lk(mtx_);
      stop_ = true;
      cv_work_.notify_all();
    }
    for (auto &t : workers_) t.join();
  }

  // Run this worker's contiguous stripe of the iteration space. Reads the job
  // fields without the lock: they are set before the workers are woken and are
  // not modified until every stripe has completed (run() waits).
  void run_stripe(size_t w) {
    const size_t lo = w * chunk_;
    size_t hi = lo + chunk_;
    if (hi > iters_) hi = iters_;
    for (size_t it = lo; it < hi; ++it) job_(ctx_, start_ + it * stride_);
  }

  void worker_loop(size_t w) {
    size_t seen = 0;
    for (;;) {
      std::unique_lock<std::mutex> lk(mtx_);
      cv_work_.wait(lk, [&] { return stop_ || generation_ != seen; });
      if (stop_) return;
      seen = generation_;
      const bool has_work = w < ntasks_;
      lk.unlock();
      if (has_work) {
        run_stripe(w);
        lk.lock();
        if (--remaining_ == 0) cv_done_.notify_one();
      }
    }
  }

  size_t nthreads_ = 1;
  std::vector<std::thread> workers_;
  std::mutex call_mtx_;  // held for a whole run()
  std::mutex mtx_;
  std::condition_variable cv_work_, cv_done_;
  bool stop_ = false;
  size_t generation_ = 0;
  // Current job, valid only while run() is running (guarded by the barrier).
  Job job_ = nullptr;
  void *ctx_ = nullptr;
  size_t start_ = 0, stride_ = 0, iters_ = 0, chunk_ = 0, ntasks_ = 0, remaining_ = 0;
};

}  // namespace

extern "C" {

size_t lingojet_gemm_pool_size() { return GemmPool::instance().size(); }

void lingojet_gemm_pool_run(size_t start, size_t end, size_t stride,
                            void (*job)(void *, size_t), void *ctx) {
  GemmPool::instance().run(start, end, stride, job, ctx);
}

}  // extern "C"
