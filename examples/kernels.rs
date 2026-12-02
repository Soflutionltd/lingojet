//! Prints the GEMM kernels this machine runs, fastest first, one per line,
//! then `scalar`: the values `LINGOJET_KERNEL` takes. CI runs the test suite
//! once per line.
//!
//! `cargo run --release --example kernels`

fn main() {
    for kernel in lingojet::gemm::available_kernels() {
        println!("{kernel}");
    }
    println!("scalar");
}
