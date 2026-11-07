//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/WildcardImport.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util_part1::import_path_str;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "WildcardImport",
            rule_set: "style",
            description: "Wildcard imports should be replaced with imports using fully qualified class names. \
                Wildcard imports can lead to naming conflicts. \
                A library update can introduce naming clashes with your classes which \
                results in compilation errors.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let exclude_imports = config
                .str_list_or("excludeImports", &["java.util.*"])
                .iter()
                .map(|i| {
                    let i = i.strip_prefix('*').unwrap_or(i);
                    i.strip_suffix('*').unwrap_or(i).to_lowercase()
                })
                .collect();
            Box::new(WildcardImport { meta: meta.clone(), exclude_imports })
        },
    }
}

struct WildcardImport {
    meta: RuleMeta,
    /// Lowercased for the case-insensitive `contains`.
    exclude_imports: Vec<String>,
}

impl Rule for WildcardImport {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &directive in ctx.nodes(IMPORT_DIRECTIVE) {
            let Some(import) = import_path_str(t, directive) else { continue };
            if !import.contains('*') {
                continue;
            }
            let lower = import.to_lowercase();
            if self.exclude_imports.iter().any(|e| lower.contains(e.as_str())) {
                continue;
            }
            ctx.report(directive, format!("{import} is a wildcard import. Replace it with fully qualified imports."));
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/WildcardImportSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    fn code() -> String {
        trim_indent(
            r#"
            import java.io.*
            import java.time.*

            class Test {
            }
            "#,
        )
    }

    #[test]
    fn should_report_all_wildcard_imports() {
        let findings = lint(super::provider(), &code());
        assert_eq!(findings.len(), 2);
        assert_eq!(messages(&findings)[0], "java.io.* is a wildcard import. Replace it with fully qualified imports.");
    }

    #[test]
    fn should_not_report_excluded_wildcard_imports() {
        assert_eq!(lint_with(super::provider(), "excludeImports: ['java.io.*']", &code()).len(), 1);
    }

    #[test]
    fn should_not_report_excluded_wildcard_imports_when_multiple_are_excluded() {
        assert!(lint_with(super::provider(), "excludeImports: ['java.io.*', 'java.time']", &code()).is_empty());
    }

    #[test]
    fn ignores_excludes_that_are_not_matching() {
        assert_eq!(lint_with(super::provider(), "excludeImports: ['other.test.*']", &code()).len(), 2);
    }

    #[test]
    fn ignores_the_default_values() {
        assert!(lint(super::provider(), "import java.util.*").is_empty());
    }

    #[test]
    fn should_not_report_any_issues() {
        let code = trim_indent(
            r#"
            package org

            import java.io.File

            class Test {
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
