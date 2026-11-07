//! Decodes everything in the given jars / class directories / JDK images in parallel and prints
//! throughput.
//!
//! ```text
//! cargo run -p ktrs_jvm --release --example scan -- a.jar b.jar $JAVA_HOME/lib/modules
//! ```
//! With `--keep-going`, failures are reported per root instead of aborting.

use std::time::Instant;

use rayon::prelude::*;

use ktrs_jvm::scan::{scan_root, ScanStats};
use ktrs_jvm::{ClasspathOptions, RootCache};

fn main() {
    let mut keep_going = false;
    let paths: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| {
            let flag = a == "--keep-going";
            keep_going |= flag;
            !flag
        })
        .collect();
    if paths.is_empty() {
        eprintln!("usage: scan [--keep-going] <jar|dir|lib/modules>...");
        std::process::exit(2);
    }

    let start = Instant::now();
    let cache = RootCache::new(ClasspathOptions::default());
    let classpath = cache.classpath(paths.iter().cloned());
    let has_class = classpath.has_package("java/lang"); // forces the parallel open + package index
    let indexed = start.elapsed();

    let results: Vec<(u32, Result<ScanStats, String>)> = (0..classpath.len() as u32)
        .into_par_iter()
        .map(|id| {
            let r = match classpath.root(id) {
                Ok(root) => scan_root(root).map_err(|e| e.to_string()),
                Err(e) => Err(format!("open: {e}")),
            };
            (id, r)
        })
        .collect();
    let elapsed = start.elapsed();

    let mut total = ScanStats::default();
    let mut failures = 0;
    for (id, r) in results {
        match r {
            Ok(s) => total += s,
            Err(e) => {
                failures += 1;
                eprintln!("FAIL {}: {e}", classpath.root_path(id).display());
                if !keep_going {
                    std::process::exit(1);
                }
            }
        }
    }
    let secs = elapsed.as_secs_f64();
    println!(
        "roots:              {} ({failures} failed)",
        classpath.len()
    );
    println!(
        "open + index:       {:.1} ms (java/lang present: {has_class})",
        indexed.as_secs_f64() * 1e3
    );
    println!("files:              {}", total.files);
    println!(
        "class files:        {} ({:.1} MB uncompressed)",
        total.class_files,
        total.class_bytes as f64 / 1e6
    );
    println!(
        "kotlin classes:     {} ({} incompatible metadata version)",
        total.kotlin_classes, total.incompatible_metadata
    );
    println!("generic signatures: {}", total.signatures);
    println!("names resolved:     {}", total.resolved_names);
    println!(".kotlin_module:     {}", total.kotlin_modules);
    println!(".kotlin_builtins:   {}", total.kotlin_builtins);
    println!("total time:         {secs:.3} s");
    println!(
        "throughput:         {:.0} classes/s, {:.1} MB/s",
        total.class_files as f64 / secs,
        total.class_bytes as f64 / 1e6 / secs
    );
    if failures > 0 {
        std::process::exit(1);
    }
}
