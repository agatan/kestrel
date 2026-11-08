//! The `ktrs` binary with the built-in rule sets.

#[cfg(not(feature = "heap-profile"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "heap-profile")]
#[global_allocator]
static GLOBAL: ktrs::heap_profile::Profiler = ktrs::heap_profile::Profiler(mimalloc::MiMalloc);

fn main() -> std::process::ExitCode {
    ktrs::run(std::env::args().skip(1).collect(), &[])
}
