//! Decodes every class file, Kotlin metadata, `.kotlin_module` and `.kotlin_builtins` in real
//! third-party jars from the local Gradle cache and in the local JDK image. Skips (with a note)
//! whatever is not present on this machine.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ktrs_jvm::scan::{scan_root, ScanStats};
use ktrs_jvm::{ClasspathOptions, Root, RootCache};

/// `(group, artifact prefix)` pairs; every version found is scanned.
const ARTIFACTS: &[(&str, &str)] = &[
    ("org.jetbrains.kotlin", "kotlin-stdlib"),
    ("org.jetbrains.kotlin", "kotlin-reflect"),
    ("org.jetbrains.kotlinx", "kotlinx-coroutines-core"),
    ("org.jetbrains.kotlinx", "kotlinx-serialization-core"),
    ("org.jetbrains.kotlinx", "kotlinx-serialization-json"),
    ("io.ktor", "ktor-server-core"),
    ("io.ktor", "ktor-client-core"),
    ("io.ktor", "ktor-http"),
    ("io.ktor", "ktor-utils"),
    ("io.ktor", "ktor-io"),
    ("com.fasterxml.jackson.core", "jackson-databind"),
    ("com.fasterxml.jackson.core", "jackson-core"),
    ("com.fasterxml.jackson.module", "jackson-module-kotlin"),
    ("com.google.guava", "guava"),
    ("org.jspecify", "jspecify"),
    ("org.checkerframework", "checker-qual"),
];

fn gradle_cache() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let p = Path::new(&home).join(".gradle/caches/modules-2/files-2.1");
    p.is_dir().then_some(p)
}

fn jars_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            jars_under(&p, out);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.ends_with(".jar")
                && !name.ends_with("-sources.jar")
                && !name.ends_with("-javadoc.jar")
            {
                out.push(p);
            }
        }
    }
}

fn find_jars() -> Vec<PathBuf> {
    let Some(cache) = gradle_cache() else {
        return Vec::new();
    };
    let mut jars = Vec::new();
    for (group, prefix) in ARTIFACTS {
        let Ok(artifacts) = std::fs::read_dir(cache.join(group)) else {
            eprintln!("skip: {group} not in gradle cache");
            continue;
        };
        for a in artifacts.flatten() {
            let name = a.file_name();
            let name = name.to_string_lossy();
            if name == *prefix || name.starts_with(&format!("{prefix}-jvm")) {
                jars_under(&a.path(), &mut jars);
            }
        }
    }
    jars.sort();
    jars
}

fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let out = std::process::Command::new("/usr/libexec/java_home")
                .output()
                .ok()?;
            Some(PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()))
        })?;
    let p = home.join("lib/modules");
    p.exists().then_some(p)
}

fn report(what: &str, stats: &ScanStats, elapsed: std::time::Duration) {
    eprintln!(
        "{what}: {} files, {} classes ({:.1} MB), {} Kotlin ({} incompatible mv), {} signatures, {} names resolved, {} .kotlin_module, {} .kotlin_builtins in {:.3}s",
        stats.files,
        stats.class_files,
        stats.class_bytes as f64 / 1e6,
        stats.kotlin_classes,
        stats.incompatible_metadata,
        stats.signatures,
        stats.resolved_names,
        stats.kotlin_modules,
        stats.kotlin_builtins,
        elapsed.as_secs_f64()
    );
}

#[test]
fn decodes_every_file_of_real_jars() {
    let jars = find_jars();
    if jars.is_empty() {
        eprintln!("skip: no jars found in the gradle cache");
        return;
    }
    let start = Instant::now();
    let cache = RootCache::new(ClasspathOptions::default());
    let classpath = cache.classpath(jars.iter().cloned());
    assert!(
        classpath.root_errors().is_empty(),
        "{:?}",
        classpath.root_errors()
    );
    let mut total = ScanStats::default();
    for id in 0..classpath.len() as u32 {
        let root = classpath.root(id).unwrap();
        let stats = scan_root(root)
            .unwrap_or_else(|e| panic!("{}: {e}", classpath.root_path(id).display()));
        total += stats;
    }
    report(&format!("{} jars", jars.len()), &total, start.elapsed());
    assert!(total.class_files > 0);
    if jars
        .iter()
        .any(|j| j.to_string_lossy().contains("kotlin-stdlib"))
    {
        assert!(total.kotlin_builtins > 0, "stdlib ships .kotlin_builtins");
        assert!(total.kotlin_modules > 0);
        assert!(classpath
            .find_class("kotlin/collections/CollectionsKt")
            .unwrap()
            .is_some());
        assert!(classpath
            .find_kotlin_builtins("kotlin/collections")
            .unwrap()
            .is_some());
    }
}

#[test]
fn decodes_every_class_of_the_jdk_image() {
    let Some(path) = jdk_image() else {
        eprintln!("skip: no JDK image");
        return;
    };
    let start = Instant::now();
    let root = Root::open(&path, ClasspathOptions::default()).unwrap();
    let opened = start.elapsed();
    let Root::JImage(image) = &root else {
        panic!("not detected as a jimage")
    };
    let stats = scan_root(&root).unwrap();
    report(
        &format!(
            "JDK image {} (opened in {:.1} ms)",
            path.display(),
            opened.as_secs_f64() * 1e3
        ),
        &stats,
        start.elapsed(),
    );
    assert!(stats.class_files > 10_000);
    // Every module descriptor parses.
    let modules: Vec<&str> = image.modules().collect();
    for m in &modules {
        image
            .module_descriptor(m)
            .unwrap_or_else(|e| panic!("{m}: {e}"));
    }
    eprintln!("{} module descriptors parsed", modules.len());
}
