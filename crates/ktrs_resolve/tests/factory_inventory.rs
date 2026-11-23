//! The inventory of diagnostic factories: every factory the sources can report is scored by a
//! conformance suite, or listed in [`UNSCORED`] with the reason. A factory nobody scores can be
//! wrong anywhere without a test seeing it (a false warning fails `-Werror` builds).
//!
//! - *reported*: every string literal of `crates/ktrs_resolve/src` that names a factory of the
//!   generated table, a deprecation pair `X` counted as `X_WARNING` and `X_ERROR`. A superset of
//!   what is reported (a name that is only compared also counts), which errs on the safe side.
//! - *scored*: the `FACTORIES` lists of `conformance_checkers.rs` (with `ALL_CASES_FACTORIES`),
//!   `conformance_body.rs` and `conformance_header.rs`.
//!
//! To measure an unscored factory before listing it:
//! `KTRS_CONFORMANCE_EXTRA_FACTORIES=A,B` on the checker suite. `cargo test --test
//! factory_inventory -- --nocapture` prints the numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Reported and scored by no suite: (factory, reason). An entry that is scored, or no longer
/// named in the sources, fails the test: the list only shrinks.
const UNSCORED: &[(&str, &str)] = &[
    ("INNER_CLASS_CONSTRUCTOR_NO_RECEIVER", "1 FP (tests/generics/kt5508.kt: supertype call of an inner class through implicit outer arguments of supertypes; resolution)"),
    ("JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY", "1 FP / 1 FN on the checker suite, not analysed yet"),
    ("OVERLOAD_RESOLUTION_AMBIGUITY", "201 TP, 5 FP / 10 FN on the checker suite (resolution and inference; 3 FP in inference/pcla and error types, 2 in multimodule/hiddenClass)"),
    ("UNREACHABLE_CODE", "kotlinc 2.4.21 does not print it: UnreachableCodeChecker is in ExtraDeclarationCheckers, which the CLI does not run (0 of the 29 test files with UNREACHABLE_CODE markup print it; `ktrs check` does not report it either, only the lint semantic model names it)"),
    ("UNRESOLVED_REFERENCE_WRONG_RECEIVER", "7 FP / 75 FN on the checker suite (resolution; companionExtensions, illegal selectors, `_` type arguments)"),
    ("UNSUPPORTED_FEATURE", "5 FP / 47 FN on the checker suite: 2 FP in classLiteral/typealiases.kt are the suite (the markup has UNSUPPORTED on a local typealias, kotlinc 2.4.21 prints the UNSUPPORTED_FEATURE message ktrs prints), 3 FP in destructuring/newDestructuringSyntax*.kt (`for ([val a, val b] in x)`: reported on `val`, kotlinc on `[`; 16 FN there on `[` forms)"),
];

/// Names of the lists that are not in the factory table: (name, reason).
const NOT_IN_TABLE: &[(&str, &str)] = &[("SYNTAX", "parser error elements (`KotlinLightParser.checkOrReportSyntaxErrors`), not a FirErrors factory")];

/// The files of `src` that name factories without reporting them.
const TABLES: &[&str] = &["checkers/factory_table.rs", "checkers/message_table.rs", "checkers/non_suppressible.rs"];

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The contents of the string literals of `text` that look like factory names.
fn name_literals(text: &str) -> impl Iterator<Item = &str> {
    text.split('"').skip(1).step_by(2).filter(|s| s.len() > 2 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
}

/// The table factories named by the literals of the sources.
fn reported() -> BTreeSet<&'static str> {
    use ktrs_resolve::checkers::factory::find;
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut out = BTreeSet::new();
    for path in files {
        if TABLES.iter().any(|t| path.ends_with(t)) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for name in name_literals(&text) {
            if let Some(f) = find(name) {
                out.insert(f.name);
            } else {
                out.extend(["_WARNING", "_ERROR"].iter().filter_map(|suffix| find(&format!("{name}{suffix}"))).filter(|f| f.deprecation.is_some()).map(|f| f.name));
            }
        }
    }
    out
}

/// The names of `const <list>: &[&str] = &[...];` in the test source `file`.
fn list(file: &str, list: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let head = format!("const {list}: &[&str] = &[");
    let start = text.find(&head).unwrap_or_else(|| panic!("{file}: no `{head}`")) + head.len();
    let end = start + text[start..].find("\n];").unwrap_or_else(|| panic!("{file}: `{list}` does not end with `];` on its own line"));
    text[start..end].lines().map(|l| l.split("//").next().expect("split yields one item")).flat_map(name_literals).map(str::to_owned).collect()
}

/// The lists of the suites: (suite, names).
fn scored() -> BTreeMap<&'static str, Vec<String>> {
    let mut checkers = list("conformance_checkers.rs", "FACTORIES");
    checkers.extend(list("conformance_checkers.rs", "ALL_CASES_FACTORIES"));
    BTreeMap::from([("checkers", checkers), ("body", list("conformance_body.rs", "FACTORIES")), ("header", list("conformance_header.rs", "FACTORIES"))])
}

#[test]
fn every_reported_factory_is_scored_or_listed() {
    let reported = reported();
    let scored = scored();
    let all_scored: BTreeSet<&str> = scored.values().flatten().map(String::as_str).collect();
    let unscored: BTreeSet<&str> = reported.iter().copied().filter(|f| !all_scored.contains(f)).collect();
    println!("factories in the table: {}", ktrs_resolve::checkers::factory::all().len());
    println!("reported (named in the sources): {}", reported.len());
    for (suite, names) in &scored {
        println!("scored by {suite}: {}", names.len());
    }
    println!("reported and scored: {}", reported.len() - unscored.len());
    println!("reported, unscored (listed in UNSCORED): {}", unscored.len());

    let listed: BTreeSet<&str> = UNSCORED.iter().map(|(f, _)| *f).collect();
    assert_eq!(listed.len(), UNSCORED.len(), "UNSCORED lists a factory twice");
    assert!(UNSCORED.iter().all(|(_, reason)| !reason.trim().is_empty()), "an UNSCORED entry has no reason");
    let missing: Vec<&str> = unscored.difference(&listed).copied().collect();
    assert!(
        missing.is_empty(),
        "reported in crates/ktrs_resolve/src and scored by no suite: {missing:?}\nmeasure them (KTRS_CONFORMANCE_EXTRA_FACTORIES on conformance_checkers) and add them to a FACTORIES list, or to UNSCORED with the reason"
    );
    let stale: Vec<&str> = listed.difference(&unscored).copied().collect();
    assert!(stale.is_empty(), "in UNSCORED but scored, or not named in the sources any more: {stale:?}");
}

/// A name that is not a factory matches nothing: the base name of a deprecation pair
/// (`X` for `X_WARNING` / `X_ERROR`), a K1 name, a typo.
#[test]
fn scored_names_are_factories() {
    let allowed: BTreeSet<&str> = NOT_IN_TABLE.iter().map(|(n, _)| *n).collect();
    for (suite, names) in scored() {
        let unknown: Vec<&String> = names.iter().filter(|n| ktrs_resolve::checkers::factory::find(n).is_none() && !allowed.contains(n.as_str())).collect();
        assert!(unknown.is_empty(), "{suite}: not in the factory table (scores nothing): {unknown:?}");
    }
}

/// The checker suite scores a case with Java sources by `JAVA_FACTORIES` and `ALL_CASES_FACTORIES`
/// only, and only names that `FACTORIES` or `ALL_CASES_FACTORIES` has.
#[test]
fn java_factories_are_scored() {
    let scored = &scored()["checkers"];
    let dead: Vec<String> = list("conformance_checkers.rs", "JAVA_FACTORIES").into_iter().filter(|n| !scored.contains(n)).collect();
    assert!(dead.is_empty(), "in JAVA_FACTORIES but not in FACTORIES (never scored): {dead:?}");
}
