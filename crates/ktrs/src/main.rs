//! The `ktrs` binary with the built-in rule sets.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    ktrs::run(std::env::args().skip(1).collect(), &[])
}
