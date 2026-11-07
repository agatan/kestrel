//! Deserializes every Kotlin class and every top-level callable of every jar under a directory
//! (default: the local Gradle cache), one classpath per jar, in parallel, and reports counts,
//! errors and throughput.
//!
//! `cargo run --release -p ktrs_resolve --example library_stress [-- <dir>]`

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;

use ktrs_jvm::classfile::ClassFile;
use ktrs_jvm::metadata::{KotlinClassHeader, KotlinClassKind, KotlinMetadata, NameResolver};
use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_resolve::library::{JvmLibraryProvider, LibraryOptions};
use ktrs_resolve::providers::{Callables, SymbolProvider};
use ktrs_sema::name::{ClassId, FqName};

fn jars_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            jars_under(&p, out);
        } else if p.extension().is_some_and(|x| x == "jar") {
            let name = p.file_name().unwrap().to_string_lossy();
            if !name.ends_with("-sources.jar") && !name.ends_with("-javadoc.jar") {
                out.push(p);
            }
        }
    }
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(&std::env::var_os("HOME").expect("HOME"))
                .join(".gradle/caches/modules-2/files-2.1")
        });
    let mut jars = Vec::new();
    jars_under(&dir, &mut jars);
    jars.sort();
    let cache = RootCache::new(ClasspathOptions::default());
    let (classes, missing, callables, errors) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    let start = Instant::now();
    let error_samples = parking_lot::Mutex::new(Vec::new());
    jars.par_iter().for_each(|jar| {
        let cp = Arc::new(cache.classpath([jar.clone()]));
        let Ok(root) = cp.root(0) else {
            errors.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let provider = JvmLibraryProvider::new(cp.clone(), LibraryOptions::default(), None);
        let mut packages = Vec::new();
        for path in root.files() {
            let Some(internal) = path.strip_suffix(".class") else {
                continue;
            };
            if internal.ends_with("module-info") || path.starts_with("META-INF/") {
                continue;
            }
            let Ok(Some(bytes)) = root.read(path) else {
                continue;
            };
            let Ok(class) = ClassFile::parse(&bytes) else {
                continue;
            };
            let Some(header) = KotlinClassHeader::read(&class) else {
                continue;
            };
            if header.kind != KotlinClassKind::Class {
                continue;
            }
            let Ok(KotlinMetadata::Class {
                name_resolver,
                class: proto,
            }) = header.decode()
            else {
                continue;
            };
            let (Ok(name), Ok(local)) = (
                name_resolver.qualified_class_name(proto.fq_name),
                name_resolver.is_local_class_name(proto.fq_name),
            ) else {
                continue;
            };
            if local {
                continue;
            }
            let id = ClassId::from_string(&name);
            packages.push(id.package());
            match provider.class_like(id) {
                Some(_) => classes.fetch_add(1, Ordering::Relaxed),
                None => missing.fetch_add(1, Ordering::Relaxed),
            };
        }
        packages.sort();
        packages.dedup();
        let mut all_packages: Vec<FqName> = packages;
        for p in root.packages() {
            all_packages.push(FqName::parse(&p.replace('/', ".")));
        }
        all_packages.sort();
        all_packages.dedup();
        let mut out = Callables::new();
        for package in all_packages {
            for name in provider.top_level_callable_names(package) {
                out.clear();
                provider.top_level_callables(package, name, &mut out);
                callables.fetch_add(out.len(), Ordering::Relaxed);
            }
        }
        let errs = provider.errors();
        errors.fetch_add(errs.len(), Ordering::Relaxed);
        let mut samples = error_samples.lock();
        for e in errs {
            if samples.len() < 30 {
                samples.push(e.to_string());
            }
        }
    });
    let elapsed = start.elapsed();
    let n = classes.load(Ordering::Relaxed);
    let c = callables.load(Ordering::Relaxed);
    println!(
        "{} jars: {} classes deserialized, {} class ids not loaded, {} top-level callables, {} errors in {:.2}s ({:.0} classes/s, {:.0} callables/s)",
        jars.len(),
        n,
        missing.load(Ordering::Relaxed),
        c,
        errors.load(Ordering::Relaxed),
        elapsed.as_secs_f64(),
        n as f64 / elapsed.as_secs_f64(),
        c as f64 / elapsed.as_secs_f64(),
    );
    for e in error_samples.lock().iter() {
        println!("  {e}");
    }
}
