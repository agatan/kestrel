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
    let config = config_from_yaml(&Yaml::Hash(root));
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
            assert_eq!(issues.len(), $n, "{:#?}", $crate::rules::detekt::test_util::messages(&issues));
        }
    };
}
