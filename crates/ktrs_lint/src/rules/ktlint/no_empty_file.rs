//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFileRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoEmptyFile.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFile",
            rule_set: RULE_SET,
            description: "Kotlin files must contain at least one declaration",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyFile { meta: meta.clone() }),
    }
}

struct NoEmptyFile {
    meta: RuleMeta,
}

impl Rule for NoEmptyFile {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let root = NodeId::ROOT;
        let non_empty = tree.children(root).any(|c| {
            tree.is_code(c)
                && tree.kind(c) != PACKAGE_DIRECTIVE
                && tree.kind(c) != IMPORT_LIST
                && !(tree.kind(c) == SCRIPT && tree.node_text(c).trim().is_empty())
        });
        if !non_empty {
            // `virtualFile.name` with Windows separators normalized.
            let path = ctx.path.replace('\\', "/");
            let name = path.rsplit('/').next().unwrap_or("");
            emit(ctx, root, 0, format!("File '{name}' should not be empty"));
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFileRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoEmptyFile";

    #[test]
    fn given_non_empty_kotlin_file_then_ignore_the_rule_for_this_file() {
        let code = "package foo\nfun main() {\n    println(\"foo\")\n}";
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn given_an_empty_kotlin_file_then_do_a_return_lint_error() {
        lint(ID, "").path("/some/path/Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }

    #[test]
    fn given_an_empty_kotlin_script_file_then_do_a_return_lint_error() {
        lint(ID, "").path("/some/path/Tmp.kts").script().assert_violations(&[(1, 1, "File 'Tmp.kts' should not be empty")]);
    }

    #[test]
    fn given_only_package_statement_in_kotlin_file_then_do_a_return_lint_error() {
        lint(ID, "package foo").path("/some/path/Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }

    #[test]
    fn given_only_import_statement_in_kotlin_file_then_do_a_return_lint_error() {
        lint(ID, "import foo.Bar").path("/some/path/Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }

    #[test]
    fn given_only_package_and_import_statements_in_kotlin_file_then_do_a_return_lint_error() {
        let code = "package foo\nimport foo.Bar";
        lint(ID, code).path("/some/path/Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }

    #[test]
    fn given_only_package_import_statements_and_comments_in_kotlin_file_then_do_a_return_lint_error() {
        let code = r#"package foo
import foo.Bar

// some comment

/*
 * some comment
 */

/**
 * some comment
 */"#;
        lint(ID, code).path("/some/path/Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }

    #[test]
    fn given_non_empty_kotlin_file_then_ignore_this_file() {
        let code = "package foo\nfun main() {\n    println(\"foo\")\n}";
        lint(ID, code).path("/some/path/Tmp.kt").assert_no_violations();
    }

    #[test]
    fn given_non_empty_kotlin_script_file_then_ignore_this_file() {
        let code = r#"plugins {
    id("ktlint-publication-library")
}

dependencies {
    implementation(projects.ktlintLogger)
    implementation(projects.ktlintRuleEngine)
    implementation(projects.ktlintCliRulesetCore)
    api(libs.assertj)
    api(libs.junit5)
    api(libs.jimfs)
}"#;
        lint(ID, code).path("/some/path/Tmp.kts").script().assert_no_violations();
    }

    #[test]
    fn windows_path_separators() {
        lint(ID, "").path("C:\\some\\path\\Tmp.kt").assert_violations(&[(1, 1, "File 'Tmp.kt' should not be empty")]);
    }
}
