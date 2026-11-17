//! Test helpers for the detekt rule ports, equivalent of detekt-test's `Rule.lint(code)`:
//! the rule runs on its own with the given rule config (no default config, no path filters)
//! and findings suppressed by `@Suppress` are dropped.

use std::path::Path;

use yaml_rust2::yaml::Hash;
use yaml_rust2::{Yaml, YamlLoader};

use crate::default_config::config_from_yaml;
use crate::engine::{Engine, Issue};
use crate::rule::RuleProvider;

/// Lint `code` (as `Test.kt`) with `provider`'s rule using an empty rule config.
pub fn lint(provider: RuleProvider, code: &str) -> Vec<Issue> {
    lint_with(provider, "", code)
}

/// Lint `code` (as `Test.kt`) with the rule configured by `rule_config` (YAML mapping body
/// of the rule's entry, e.g. `"threshold: 3\nignoreAnnotated: ['Foo']"`).
pub fn lint_with(provider: RuleProvider, rule_config: &str, code: &str) -> Vec<Issue> {
    lint_file(provider, rule_config, "Test.kt", code)
}

/// Lint `code` stored at `path` (relative to the project base, e.g. `src/main/kotlin/a/Foo.kt`).
pub fn lint_file(provider: RuleProvider, rule_config: &str, path: &str, code: &str) -> Vec<Issue> {
    lint_file_in(provider, rule_config, path, code, false)
}

/// [`lint_with`] for a detekt 1.x task (the rule emulates detekt 1.23.8, see
/// [`crate::detekt1::emulates_1x`]).
pub fn lint_1x(provider: RuleProvider, rule_config: &str, code: &str) -> Vec<Issue> {
    lint_file_in(provider, rule_config, "Test.kt", code, true)
}

/// The config of a test: `rule_config` as the rule's entry, plus the detekt 1.x marker.
fn test_config(provider: &RuleProvider, rule_config: &str, detekt1: bool) -> crate::config::Config {
    let mut rule = match YamlLoader::load_from_str(rule_config).expect("valid rule config YAML").into_iter().next() {
        Some(Yaml::Hash(h)) => h,
        None | Some(Yaml::Null) => Hash::new(),
        Some(other) => panic!("rule config must be a mapping, got {other:?}"),
    };
    rule.entry(Yaml::String("active".to_owned())).or_insert(Yaml::Boolean(true));
    let mut set = Hash::new();
    set.insert(Yaml::String(provider.meta.id.to_owned()), Yaml::Hash(rule));
    let mut root = Hash::new();
    root.insert(Yaml::String(provider.meta.rule_set.to_owned()), Yaml::Hash(set));
    if detekt1 {
        root.insert(Yaml::String(crate::detekt1::DETEKT1_MARKER.to_owned()), Yaml::Boolean(true));
    }
    config_from_yaml(&Yaml::Hash(root))
}

fn lint_file_in(provider: RuleProvider, rule_config: &str, path: &str, code: &str, detekt1: bool) -> Vec<Issue> {
    let config = test_config(&provider, rule_config, detekt1);
    let engine = Engine::new(std::slice::from_ref(&provider), &config, Path::new("/project")).expect("valid path filters");
    let full = format!("/project/{path}");
    let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(code) } else { ktrs_syntax::parse_file(code) };
    let mut issues = engine.lint(&full, &tree);
    issues.sort_by_key(|i| (i.finding.start, i.finding.end));
    issues
}

/// `(line, column)` of each finding's start (detekt `hasStartSourceLocations`).
pub fn starts(issues: &[Issue]) -> Vec<(u32, u32)> {
    issues.iter().map(|i| (i.line, i.column)).collect()
}

/// `(start, end)` text offsets of each finding (detekt `hasTextLocations`).
pub fn text_locations(issues: &[Issue]) -> Vec<(u32, u32)> {
    issues.iter().map(|i| (i.finding.start, i.finding.end)).collect()
}

/// Messages of the findings.
pub fn messages(issues: &[Issue]) -> Vec<&str> {
    issues.iter().map(|i| i.finding.message.as_str()).collect()
}

/// Source text of the reported range of each finding.
pub fn reported_texts<'a>(issues: &[Issue], code: &'a str) -> Vec<&'a str> {
    issues.iter().map(|i| &code[i.finding.start as usize..i.finding.end as usize]).collect()
}

/// Offsets of `needle`'s first occurrence (convenience for `hasTextLocations("foo")`).
pub fn text_location_of(code: &str, needle: &str) -> (u32, u32) {
    let s = code.find(needle).unwrap_or_else(|| panic!("{needle:?} not found in code"));
    (s as u32, (s + needle.len()) as u32)
}

/// Kotlin's `String.trimIndent()` (detekt tests write snippets as `"""...""".trimIndent()`).
pub fn trim_indent(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    let indent_width = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let min = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent_width(l)).min().unwrap_or(0);
    let last = lines.len() - 1;
    lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !((*i == 0 || *i == last) && l.trim().is_empty()))
        .map(|(_, l)| l.chars().skip(min).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn trim_indent_matches_kotlin() {
    assert_eq!(trim_indent("\n    fun f() {\n        x\n\n    }\n"), "fun f() {\n    x\n\n}");
}

/// One ported detekt test case asserting the number of findings:
/// `count_case!(test_name, "rule: config", r#"kotlin code"#, expected_count);`
/// The code is passed through `trim_indent` (detekt snippets use `.trimIndent()`).
#[macro_export]
macro_rules! count_case {
    ($name:ident, $cfg:expr, $code:expr, $n:expr) => {
        #[test]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let issues = $crate::rules::detekt::test_util::lint_with(super::provider(), $cfg, &code);
            assert_eq!(issues.len(), $n, "{:#?} {:?}", $crate::rules::detekt::test_util::messages(&issues), $crate::rules::detekt::test_util::starts(&issues));
        }
    };
}

/// Classpath of type-resolution tests: kotlin-stdlib, the JDK image and kotlinx-coroutines
/// (detekt's `KotlinEnvironmentContainer` puts the coroutines jars on the test classpath).
/// `None` (tests are skipped) when the stdlib is not in the local Gradle cache.
pub fn typed_classpath() -> Option<Vec<std::path::PathBuf>> {
    use ktrs_resolve::harness::{gradle_cache_jar, jdk_image, stdlib_jar};
    let mut cp = vec![stdlib_jar()?];
    cp.extend(jdk_image());
    cp.extend(gradle_cache_jar("org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm", "1.10.2").or_else(|| gradle_cache_jar("org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm", "1.9.0")));
    cp.extend(gradle_cache_jar("org.jetbrains.kotlinx", "kotlinx-coroutines-test-jvm", "1.10.2").or_else(|| gradle_cache_jar("org.jetbrains.kotlinx", "kotlinx-coroutines-test-jvm", "1.9.0")));
    Some(cp)
}

/// detekt-test's `lintWithContext(env, code)`: resolves `code` (as `Test.kt`, plus `extra`
/// files of the same module) against [`typed_classpath`] and runs the rule with type
/// resolution. `None` when the stdlib is unavailable.
pub fn lint_typed_files(provider: RuleProvider, rule_config: &str, code: &str, extra: &[&str]) -> Option<Vec<Issue>> {
    lint_typed_files_with_language(provider, rule_config, code, extra, ktrs_resolve::session::LanguageVersionSettings {
        language_version: ktrs_sema::typesystem::LanguageVersion::KOTLIN_2_4,
        ..Default::default()
    })
}

/// Run a typed upstream case with its actual compiler language settings.
pub fn lint_typed_files_with_language(provider: RuleProvider, rule_config: &str, code: &str, extra: &[&str], language: ktrs_resolve::session::LanguageVersionSettings) -> Option<Vec<Issue>> {
    let named = extra.iter().enumerate().map(|(i, t)| (format!("Extra{i}.kt"), *t)).collect::<Vec<_>>();
    let named = named.iter().map(|(n,t)| (n.as_str(),*t)).collect::<Vec<_>>();
    lint_typed_named_files_with_language(provider, rule_config, code, &named, language)
}

/// Additional Java sources retain their `.java` extension for the Java source provider.
pub fn lint_typed_named_files_with_language(provider: RuleProvider, rule_config: &str, code: &str, extra: &[(&str, &str)], language: ktrs_resolve::session::LanguageVersionSettings) -> Option<Vec<Issue>> {
    lint_typed_in(provider, rule_config, code, extra, language, false)
}

/// [`lint_typed`] for a detekt 1.x task (the rule emulates detekt 1.23.8, see
/// [`crate::detekt1::emulates_1x`]).
pub fn lint_typed_1x(provider: RuleProvider, rule_config: &str, code: &str) -> Option<Vec<Issue>> {
    lint_typed_in(provider, rule_config, code, &[], ktrs_resolve::session::LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion::KOTLIN_2_4, ..Default::default() }, true)
}

fn lint_typed_in(provider: RuleProvider, rule_config: &str, code: &str, extra: &[(&str, &str)], language: ktrs_resolve::session::LanguageVersionSettings, detekt1: bool) -> Option<Vec<Issue>> {
    let config = test_config(&provider, rule_config, detekt1);
    let engine = Engine::with_type_resolution(std::slice::from_ref(&provider), &config, Path::new("/project")).expect("valid path filters");
    lint_typed_with_engine(&engine, code, extra, language)
}

/// Resolves `code` (as `Test.kt`, plus `extra` files of the same module) against
/// [`typed_classpath`] and lints it with `engine`. `None` when the stdlib is unavailable.
fn lint_typed_with_engine(engine: &Engine, code: &str, extra: &[(&str, &str)], language: ktrs_resolve::session::LanguageVersionSettings) -> Option<Vec<Issue>> {
    let classpath = typed_classpath()?;
    let mut files = vec![("Test.kt".to_owned(), code.to_owned())];
    files.extend(extra.iter().map(|(name, text)| (name.to_string(), text.to_string())));
    let module = ktrs_resolve::harness::MemoryModule {
        name: "main".into(),
        files,
        dependencies: vec![],
        friends: vec![],
        language,
    };
    let project = ktrs_resolve::harness::build(&[module], &classpath).resolve_all();
    let header: Vec<_> = project.diagnostics.iter().filter(|(d, _)| d.file.raw() == 0).map(|(d, _)| d.clone()).collect();
    let tree = &project.trees[0];
    let mut issues = ktrs_resolve::body::pipeline::with_big_stacks(|| {
        let semantic = ktrs_resolve::semantic::FileSemantic::new(project.phase, ktrs_sema::hir::FileId::new(0), tree, header)
            .with_source_trees(|id| project.trees.get(id as usize));
        engine.lint_with_semantic("/project/Test.kt", tree, Some(&semantic))
    });
    issues.sort_by_key(|i| (i.finding.start, i.finding.end));
    Some(issues)
}

pub fn lint_typed(provider: RuleProvider, rule_config: &str, code: &str) -> Option<Vec<Issue>> {
    lint_typed_files(provider, rule_config, code, &[])
}

/// A ported detekt type-resolution test asserting the number of findings (skipped without the
/// stdlib): `typed_case!(name, "rule: config", r#"code"#, n);`.
#[macro_export]
macro_rules! typed_case {
    ($name:ident, $cfg:expr, $code:expr, $n:expr) => {
        #[test]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let Some(issues) = $crate::rules::detekt::test_util::lint_typed(super::provider(), $cfg, &code) else { return };
            assert_eq!(issues.len(), $n, "{:#?} {:?}", $crate::rules::detekt::test_util::messages(&issues), $crate::rules::detekt::test_util::starts(&issues));
        }
    };
}

#[cfg(test)]
mod semantic_smoke {
    use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
    use ktrs_syntax::kind::SyntaxKind::*;

    /// Reports every resolved call with its callee, receivers and type.
    struct Dump(RuleMeta);
    impl Rule for Dump {
        fn meta(&self) -> &RuleMeta {
            &self.0
        }
        fn check(&self, ctx: &mut FileContext<'_>) {
            let sem = ctx.semantic().expect("typed");
            let mut out = Vec::new();
            for &n in ctx.nodes(CALL_EXPRESSION) {
                let Some(c) = sem.call(n) else {
                    out.push((n, format!("unresolved {}", ctx.tree.node_text(n))));
                    continue;
                };
                let info = c.symbol().info();
                out.push((
                    n,
                    format!(
                        "{} {:?} d={:?} e={:?} args={} ty={:?}",
                        info.fq_name,
                        info.origin,
                        c.dispatch_receiver(),
                        c.extension_receiver(),
                        c.arguments().len(),
                        sem.expression_type(n)
                    ),
                ));
            }
            for (n, m) in out {
                ctx.report(n, m);
            }
        }
    }

    fn provider() -> RuleProvider {
        RuleProvider {
            meta: RuleMeta { id: "Dump", rule_set: "test", description: "", active_by_default: true, requires_types: true, autocorrect: false },
            create: |m, _| Box::new(Dump(m.clone())),
        }
    }

    #[test]
    fn implicit_invoke_reference_is_variable_but_call_is_invoke() {
        struct Check(RuleMeta);
        impl Rule for Check {
            fn meta(&self) -> &RuleMeta { &self.0 }
            fn check(&self, ctx: &mut FileContext<'_>) {
                let sem = ctx.semantic().expect("typed");
                let calls = ctx.nodes(CALL_EXPRESSION);
                assert_eq!(calls.len(), 1);
                let call = calls[0];
                let name = ctx.tree.children(call).find(|n| ctx.tree.kind(*n) == REFERENCE_EXPRESSION).expect("callee name");
                let reference = sem.reference(name).expect("variable reference");
                let declaration = ctx.nodes(PROPERTY)[0];
                assert_eq!(reference.handle, sem.declaration(declaration).expect("property").handle);
                let resolved_call = sem.call(call).expect("invoke call");
                assert!(resolved_call.info.is_implicit_invoke);
                assert_eq!(resolved_call.symbol().info().name, "invoke");
                assert_ne!(reference.handle, resolved_call.symbol().handle);
            }
        }
        let provider = RuleProvider {
            meta: RuleMeta { id: "CheckInvoke", rule_set: "test", description: "", active_by_default: true, requires_types: true, autocorrect: false },
            create: |m, _| Box::new(Check(m.clone())),
        };
        let issues = super::lint_typed(provider, "", "class A { private val f: () -> Int = { 1 }\n fun g() = f() }").expect("Kotlin stdlib required");
        assert!(issues.is_empty());
    }

    #[test]
    fn symbol_kind_fq_name_and_visibility_agree_with_info() {
        struct Check(RuleMeta);
        impl Rule for Check {
            fn meta(&self) -> &RuleMeta {
                &self.0
            }
            fn check(&self, ctx: &mut FileContext<'_>) {
                let sem = ctx.semantic().expect("typed");
                let mut symbols = Vec::new();
                for &n in ctx.nodes(REFERENCE_EXPRESSION) {
                    symbols.extend(sem.reference(n));
                }
                for &n in ctx.nodes(CALL_EXPRESSION) {
                    symbols.extend(sem.call(n).map(|c| c.symbol()));
                }
                for kind in [CLASS, OBJECT_DECLARATION, FUN, PROPERTY, VALUE_PARAMETER, TYPE_PARAMETER, TYPEALIAS, ENUM_ENTRY, FUNCTION_LITERAL] {
                    for &n in ctx.nodes(kind) {
                        symbols.extend(sem.declaration(n));
                    }
                }
                let mut kinds = std::collections::BTreeSet::new();
                for s in symbols {
                    let info = s.info();
                    assert_eq!(s.kind(), info.kind, "{}", info.fq_name);
                    assert_eq!(s.fq_name(), info.fq_name);
                    assert_eq!(s.visibility(), info.visibility, "{}", info.fq_name);
                    kinds.insert(format!("{:?}", info.kind));
                }
                ctx.report(ktrs_syntax::NodeId::ROOT, kinds.into_iter().collect::<Vec<_>>().join(","));
            }
        }
        let provider = RuleProvider {
            meta: RuleMeta { id: "CheckSymbols", rule_set: "test", description: "", active_by_default: true, requires_types: true, autocorrect: false },
            create: |m, _| Box::new(Check(m.clone())),
        };
        let code = "import java.time.LocalDate\ntypealias N = Int\nenum class E { A }\nobject O { internal val x = 1 }\n\
            class C<T>(private val p: T, q: Int) {\n    protected var r: N = q\n    companion object { const val K = 1 }\n    fun <U> g(u: U): T {\n        val l = listOf(u).map { it }\n        LocalDate.now()\n        println(E.A.name + O.x + K + r + l.size)\n        return p\n    }\n}\n\
            fun String.ext() = length\nfun mk() = C(\"\", 2)\n";
        let Some(issues) = super::lint_typed(provider, "", code) else { return };
        assert_eq!(
            super::messages(&issues),
            vec!["AnonymousFunction,Class,Constructor,EnumClass,EnumEntry,Function,LocalVariable,Object,Property,TypeAlias,TypeParameter,ValueParameter"]
        );
    }

    #[test]
    fn calls_and_types() {
        let code = "import java.time.LocalDate\nfun f(s: String?, l: List<Int>) {\n    LocalDate.now()\n    s?.substring(1)\n    l.map { it + 1 }\n    listOf(1, 2, 3)\n}\n";
        let Some(issues) = super::lint_typed(provider(), "", code) else { return };
        let msgs = super::messages(&issues);
        assert_eq!(
            msgs,
            vec![
                "java.time.LocalDate.now JavaLibrary d=None e=None args=0 ty=Some(ft<java.time.LocalDate, java.time.LocalDate?>)",
                "kotlin.text.substring Library d=None e=Some(kotlin.String) args=1 ty=Some(kotlin.String?)",
                "kotlin.collections.map Library d=None e=Some(kotlin.collections.List<kotlin.Int>) args=1 ty=Some(kotlin.collections.List<kotlin.Int>)",
                "kotlin.collections.listOf Library d=None e=None args=3 ty=Some(kotlin.collections.List<kotlin.Int>)",
            ]
        );
    }
}

/// [`typed_case!`] for a case that cannot pass yet because the resolver lacks a fact; the reason
/// documents the gap.
#[macro_export]
macro_rules! typed_case_ignored {
    ($reason:literal, $name:ident, $cfg:expr, $code:expr, $n:expr) => {
        #[test]
        #[ignore = $reason]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let Some(issues) = $crate::rules::detekt::test_util::lint_typed(super::provider(), $cfg, &code) else { return };
            assert_eq!(issues.len(), $n, "{:#?} {:?}", $crate::rules::detekt::test_util::messages(&issues), $crate::rules::detekt::test_util::starts(&issues));
        }
    };
}

/// A ported type-resolution test asserting the findings' start locations (line, column).
#[macro_export]
macro_rules! typed_starts {
    ($name:ident, $cfg:expr, $code:expr, [$(($l:expr, $c:expr)),* $(,)?]) => {
        #[test]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let Some(issues) = $crate::rules::detekt::test_util::lint_typed(super::provider(), $cfg, &code) else { return };
            assert_eq!($crate::rules::detekt::test_util::starts(&issues), vec![$(($l, $c)),*], "{:#?}", $crate::rules::detekt::test_util::messages(&issues));
        }
    };
}

/// A ported type-resolution test asserting the findings' messages.
#[macro_export]
macro_rules! typed_messages {
    ($name:ident, $cfg:expr, $code:expr, [$($m:expr),* $(,)?]) => {
        #[test]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let Some(issues) = $crate::rules::detekt::test_util::lint_typed(super::provider(), $cfg, &code) else { return };
            let expected: Vec<&str> = vec![$($m),*];
            assert_eq!($crate::rules::detekt::test_util::messages(&issues), expected);
        }
    };
}

/// [`typed_messages!`] for a case that cannot pass yet because the resolver lacks a fact.
#[macro_export]
macro_rules! typed_messages_ignored {
    ($reason:literal, $name:ident, $cfg:expr, $code:expr, [$($m:expr),* $(,)?]) => {
        #[test]
        #[ignore = $reason]
        fn $name() {
            let code = $crate::rules::detekt::test_util::trim_indent($code);
            let Some(issues) = $crate::rules::detekt::test_util::lint_typed(super::provider(), $cfg, &code) else { return };
            let expected: Vec<&str> = vec![$($m),*];
            assert_eq!($crate::rules::detekt::test_util::messages(&issues), expected);
        }
    };
}
