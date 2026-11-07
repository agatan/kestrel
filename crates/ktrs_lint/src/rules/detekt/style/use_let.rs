//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseLet.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Use `?.let {}` instead of if/else with a null block when checking for nullable values";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UseLet",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UseLet { meta: meta.clone() }),
    }
}

struct UseLet {
    meta: RuleMeta,
}

impl Rule for UseLet {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            let Some(condition) = t.if_condition(if_).filter(|c| t.kind(*c) == BINARY_EXPRESSION) else { continue };
            if (t.is_null_check(condition, true) && is_expression_null(t, t.if_then(if_)))
                || (t.is_null_check(condition, false) && is_expression_null(t, t.if_else(if_)))
            {
                ctx.report(if_, DESCRIPTION);
            }
        }
    }
}

fn is_expression_null(t: &SyntaxTree, branch: Option<NodeId>) -> bool {
    let Some(branch) = branch else { return false };
    let statement = match t.kind(branch) {
        BLOCK => match t.block_statements(branch)[..] {
            [single] => single,
            _ => return false,
        },
        NULL | BOOLEAN_CONSTANT | INTEGER_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT => branch,
        _ => return false,
    };
    // `KtPsiUtil.isNullConstant`.
    t.kind(t.deparenthesize(statement)) == NULL
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseLetSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    #[test]
    fn it_forbids_all_not_null_else_null_combinations() {
        let conditions = [
            ("1 == null", false, true),
            ("null == 1", false, true),
            ("1 == 1", false, false),
            ("null == null", false, true),
            ("1 != null", true, false),
            ("null != 1", true, false),
            ("1 != 1", false, false),
            ("null != null", true, false),
        ];
        let exprs = [("1", false), ("null", true), ("{ 1 }", false), ("{ null }", true)];
        for (condition, is_non_null_check, is_null_check) in conditions {
            for (left, left_is_null) in exprs {
                for (right, right_is_null) in exprs {
                    let code = format!("fun test() = if ({condition}) {left} else {right}");
                    let should_fail = (is_non_null_check && right_is_null) || (is_null_check && left_is_null);
                    let findings = lint(super::provider(), &code);
                    if should_fail {
                        assert_eq!(messages(&findings), [super::DESCRIPTION], "{code}");
                    } else {
                        assert!(findings.is_empty(), "{code}");
                    }
                }
            }
        }
    }

    #[test]
    fn do_not_capture_blocks_that_have_multiple_expressions() {
        let code = trim_indent(
            r#"
            fun testCallToCreateTempFile(s: String?) {
                val x = if (s == null) {
                    println("foo")
                    null
                } else {
                    "x"
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn it_allows_the_following_expressions_currently() {
        let code = trim_indent(
            r#"
            fun testCallToCreateTempFile() {
                val x: String? = "abc"
                if (x == null) println(x) else null
                if (x is String) println(x)
                if (x != null) { println(x) }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
