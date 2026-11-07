//! Compares our tree dumps against `compiler/psi/psi-impl/testData/psi` of the Kotlin repo.
//!
//! Set `KOTLIN_REPO` to a checkout of https://github.com/JetBrains/kotlin (defaults to
//! `~/repos/src/github.com/JetBrains/kotlin`). The test data is not vendored.
//! `KTRS_PSI_FILTER=substring` restricts the files; `KTRS_PSI_VERBOSE=1` prints diffs.

use std::path::{Path, PathBuf};

fn kotlin_repo() -> Option<PathBuf> {
    let p = std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap()).join("repos/src/github.com/JetBrains/kotlin"));
    p.join("compiler/psi/psi-impl/testData/psi").is_dir().then_some(p)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, out);
        } else if matches!(p.extension().and_then(|e| e.to_str()), Some("kt") | Some("kts")) {
            out.push(p);
        }
    }
}

/// Collapse `KDoc` subtrees of the expected dump into a single `KDoc('text')` line, since we
/// keep doc comments as single tokens.
fn normalize_expected(s: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed == "KDoc" {
            let indent = line.len() - trimmed.len();
            let mut text = String::new();
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                let t = l.trim_start();
                if l.len() - t.len() <= indent {
                    break;
                }
                if let Some(start) = t.find(")('") {
                    if t.starts_with("PsiElement(") || t.starts_with("PsiWhiteSpace(") {
                        text.push_str(&t[start + 3..t.len() - 2]);
                    }
                } else if let Some(rest) = t.strip_prefix("PsiWhiteSpace('") {
                    text.push_str(&rest[..rest.len() - 2]);
                }
                i += 1;
            }
            out.push_str(&" ".repeat(indent));
            out.push_str("KDoc('");
            out.push_str(&text);
            out.push_str("')\n");
            continue;
        }
        out.push_str(line);
        out.push('\n');
        i += 1;
    }
    out
}

#[test]
fn psi_testdata() {
    let Some(repo) = kotlin_repo() else {
        eprintln!("KOTLIN_REPO not found; skipping");
        return;
    };
    let root = repo.join("compiler/psi/psi-impl/testData/psi");
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    let filter = std::env::var("KTRS_PSI_FILTER").ok();
    let verbose = std::env::var("KTRS_PSI_VERBOSE").is_ok();
    let (mut pass, mut total) = (0, 0);
    let mut failed = Vec::new();
    for f in &files {
        let expected_path = f.with_extension("txt");
        let Ok(expected) = std::fs::read_to_string(&expected_path) else { continue };
        if let Some(flt) = &filter {
            if !f.to_string_lossy().contains(flt.as_str()) {
                continue;
            }
        }
        total += 1;
        // `ParsingTestCase.loadFile` trims the source text.
        let src = std::fs::read_to_string(f).unwrap().trim().to_owned();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let tree = std::panic::catch_unwind(|| {
            if name.ends_with(".kts") {
                ktrs_syntax::parse_script(&src)
            } else {
                ktrs_syntax::parse_file(&src)
            }
        });
        let Ok(tree) = tree else {
            failed.push(format!("{} (panic)", f.strip_prefix(&root).unwrap().display()));
            continue;
        };
        assert_eq!(tree.node_text(ktrs_syntax::NodeId::ROOT), src, "lossless");
        let actual = tree.debug_dump(&name);
        let exp = normalize_expected(expected.trim());
        if actual.trim() == exp.trim() {
            pass += 1;
        } else {
            failed.push(f.strip_prefix(&root).unwrap().display().to_string());
            if verbose {
                let a: Vec<&str> = actual.trim().lines().collect();
                let e: Vec<&str> = exp.trim().lines().collect();
                let first = a.iter().zip(e.iter()).position(|(x, y)| x != y).unwrap_or(a.len().min(e.len()));
                eprintln!("=== {} (first diff at line {})", f.display(), first + 1);
                for i in first.saturating_sub(5)..(first + 10).min(e.len().max(a.len())) {
                    eprintln!("  exp| {}", e.get(i).unwrap_or(&""));
                    eprintln!("  act| {}", a.get(i).unwrap_or(&""));
                }
            }
        }
    }
    std::fs::write(std::env::temp_dir().join("ktrs_psi_failed.txt"), failed.join("\n")).unwrap();
    eprintln!("PSI testdata: {pass}/{total} passed (failed list: $TMPDIR/ktrs_psi_failed.txt)");
    let min: usize = std::env::var("KTRS_PSI_MIN_PASS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    assert!(pass >= min, "pass count {pass} < required {min}");
}
