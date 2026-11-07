//! Checker tests over header-resolved snippets (declarations and type refs; bodies are not
//! resolved here).

use ktrs_sema::symbols::SessionId;

use crate::harness::{build, stdlib_jar, MemoryModule, MemoryProject};
use crate::session::LanguageVersionSettings;

use super::context::NoBodies;
use super::factory::DiagnosticSettings;
use super::registry::Checkers;
use super::{check_file, finish_file, FileInput};

/// Runs the header phases and the JVM checkers on `text`; diagnostics as
/// `FACTORY@start..end "text"(args)` lines, sorted by position.
pub fn check(text: &str) -> Vec<String> {
    check_with(text, &DiagnosticSettings::default())
}

pub fn check_with(text: &str, settings: &DiagnosticSettings) -> Vec<String> {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let p: MemoryProject = build(
        &[MemoryModule {
            name: "main".into(),
            files: vec![("test.kt".into(), text.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &classpath,
    );
    let header: Vec<_> = p.run_header_phases().into_iter().map(|(d, _)| d).collect();
    let input = FileInput { r: &p.resolver, session: SessionId(0), file_idx: 0, tree: &p.trees[0], bodies: &NoBodies, settings };
    let mut all = check_file(&input, Checkers::jvm());
    all.extend(header);
    let mut out: Vec<(u32, String)> = finish_file(&input, all)
        .into_iter()
        .filter_map(|d| {
            let (s, e) = d.range(&p.trees[0])?;
            let args = if d.args.is_empty() { String::new() } else { format!("({})", d.args.join("; ")) };
            Some((s, format!("{}@{s}..{e} {:?}{args}", d.factory, &text[s as usize..e as usize])))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, s)| s).collect()
}

fn names(v: &[String]) -> Vec<&str> {
    v.iter().map(|s| s.split('@').next().unwrap()).collect()
}

#[test]
fn modifiers() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("private public fun f() {}\nabstract open class A\nopen interface I\nclass B { lateinit lateinit var x: String }\nenum fun g() {}\n");
    assert_eq!(
        d,
        vec![
            r#"INCOMPATIBLE_MODIFIERS@0..7 "private"(private; public)"#,
            r#"INCOMPATIBLE_MODIFIERS@8..14 "public"(public; private)"#,
            r#"REDUNDANT_MODIFIER@35..39 "open"(open; abstract)"#,
            r#"REDUNDANT_MODIFIER_FOR_TARGET@48..52 "open"(open; interface)"#,
            r#"REPEATED_MODIFIER@84..92 "lateinit"(lateinit)"#,
            r#"WRONG_MODIFIER_TARGET@109..113 "enum"(enum; top level function)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn modifier_targets_and_parents() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("inner class A\nclass B { inner class C; override val x = 1 }\nobject O { protected fun f() {} }\nfun h(vararg val x: Int) {}\n");
    assert_eq!(names(&d), vec!["WRONG_MODIFIER_CONTAINING_DECLARATION", "WRONG_MODIFIER_CONTAINING_DECLARATION"], "{d:#?}");
}

#[test]
fn redundant_nullable_and_final_bound() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("fun f(x: String??): List<Int??>? = null\nfun <T : String> g(t: T) = t\ntypealias N = String?\nval n: N? = null\n");
    assert_eq!(
        d,
        vec![
            r#"REDUNDANT_NULLABLE@16..17 "?""#,
            r#"REDUNDANT_NULLABLE@29..30 "?""#,
            r#"FINAL_UPPER_BOUND@49..55 "String"(String)"#,
            r#"REDUNDANT_NULLABLE@99..100 "?""#,
        ],
        "{d:#?}"
    );
}

#[test]
fn suppression_and_warning_levels() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("@Suppress(\"REDUNDANT_NULLABLE\") fun f(x: String??) {}\n@Suppress(\"warnings\") fun g(x: Int??) {}\nfun h(x: Int??) {}\n");
    assert_eq!(names(&d), vec!["REDUNDANT_NULLABLE"], "{d:#?}");
    let mut s = DiagnosticSettings::default();
    s.warning_levels.insert("REDUNDANT_NULLABLE".into(), ktrs_project::WarningLevel::Disabled);
    assert!(check_with("fun h(x: Int??) {}\n", &s).is_empty());
    let d = check("@file:Suppress(\"REDUNDANT_NULLABLE\")\nfun h(x: Int??) {}\n@Suppress(\"UNRESOLVED_REFERENCE\") fun u(x: Unknown) {}\n");
    assert_eq!(names(&d), vec!["ERROR_SUPPRESSION"], "{d:#?}");
}
