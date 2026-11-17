//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ReturnFromFinally.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Do not return within a finally statement. This can discard exceptions.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "ReturnFromFinally", rule_set: "exceptions", description: DESCRIPTION, active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| Box::new(ReturnFromFinally { meta: meta.clone(), ignore_labeled: config.bool_or("ignoreLabeled", false), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct ReturnFromFinally {
    meta: RuleMeta,
    ignore_labeled: bool,
    /// detekt 1.23.8 also reports a `Unit` finally block of a `Unit` try used as an expression
    /// (no `returnsNonUnitType()` in `ReturnFromFinally.visitTryExpression` of 1.23.8).
    detekt1: bool,
}

impl Rule for ReturnFromFinally {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &try_expr in ctx.nodes(TRY) {
            let Some(finally) = t.first_child_of_kind(try_expr, FINALLY) else { continue };
            let Some(final_expression) = t.first_child_of_kind(finally, BLOCK) else { continue };
            let final_type = sem.expression_type(final_expression);
            let type_equals = !t.block_statements(final_expression).is_empty() && final_type.map(|x| x.handle) == sem.expression_type(try_expr).map(|x| x.handle);
            if is_used_as_expression(t, sem, try_expr) && type_equals && (self.detekt1 || final_type.is_some_and(|ty| !ty.is_unit())) {
                ctx.report(finally, "Contents of the finally block do not affect the result of the expression.");
            }
            let range = t.node(final_expression);
            let (start, end) = (range.start, range.end);
            for r in t.descendants(final_expression).filter(|d| t.kind(*d) == RETURN).collect::<Vec<_>>() {
                // `parentOfType<KtCallableDeclaration>()` must contain the finally block.
                let target = t.strict_parent_of_kinds(r, &[FUN, FUNCTION_LITERAL, PROPERTY, VALUE_PARAMETER, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, DESTRUCTURING_DECLARATION_ENTRY]);
                let inside = target.is_some_and(|f| t.start(f) <= start && end <= t.end(f));
                if inside && (!self.ignore_labeled || t.target_label(r).is_none()) {
                    ctx.report(r, DESCRIPTION);
                }
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ReturnFromFinallySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(should_report, "", r#"fun x() {
    try {
    } finally {
        return
    }
}"#, 1);
    typed_case!(should_not_report, "", r#"fun x() {
    try {
    } finally {
    }
}"#, 0);
    typed_case!(should_report_2, "", r#"fun x() {
    try {
    } finally {
        if (1 == 1) {
            return
        }
    }
}"#, 1);
    typed_case!(should_not_report_2, "", r#"fun x() {
    try {
    } finally {
        fun y() {
            return
        }
        y()
    }
}"#, 0);
    typed_case!(should_report_when_ignorelabeled_is_false, "", r#"fun x() {
    label@{
        try {
        } finally {
            return@label
        }
    }
}"#, 1);
    typed_case!(should_not_report_when_ignorelabeled_is_true, "ignoreLabeled: true", r#"fun x() {
    label@{
        try {
        } finally {
            return@label
        }
    }
}"#, 0);
    typed_case!(should_report_2_2, "", r#"val expression = try {
    "try"
} catch (e: Exception) {
    "exception"
} finally {
    "finally"
}"#, 1);
    typed_case!(should_report_2_2_2, "", r#"fun expression() = try {
    "try"
} catch (e: Exception) {
    "exception"
} finally {
    "finally"
}"#, 1);
    typed_case!(should_report_2_2_2_2, "", r#"fun expression() = try {
    "try"
} catch (e: Exception) {
    "exception"
} finally {
    compute()
}

fun compute(): String = "value""#, 1);
    typed_case!(shouldn_t_report, "", r#"val expression = try {
    "try"
} catch (e: Exception) {
    "exception"
}"#, 0);
    typed_case!(shouldn_t_report_2, "", r#"fun expression() = try {
    "try"
} catch (e: Exception) {
    "exception"
}"#, 0);
    typed_case!(shouldn_t_report_2_2, "", r#"fun expression() {
    try {
        "try"
    } catch (e: Exception) {
        "exception"
    } finally {
        "finally"
    }
}"#, 0);
    typed_case!(shouldn_t_report_2_2_2, "", r#"val expression = try {
    "try"
} catch (e: Exception) {
    "exception"
} finally {
    println("finally")
}"#, 0);
    typed_case!(should_report_2_2_2_2_2, "", r#"val property: String = "property"
val expression = try {
    "try"
} catch (e: Exception) {
    "exception"
} finally {
    println("finally")
    property
}"#, 1);
    typed_case!(should_report_for_inlined_try_block_returning_a_non_unit_type, "", r#"fun tidyUpButReturnInt(): Int {
    println("Tidying up...")
    return 3
}

fun foo(): Int = try {
    1 + 2
} finally {
    tidyUpButReturnInt()
}"#, 1);
    typed_case!(shouldn_t_report_for_inlined_try_block_returning_unit, "", r#"fun doSomething(): Unit = println("I am busy")
fun tidyUp(): Unit = println("Cleaning up after myself, but returning Unit")

fun bar(): Unit = try {
    doSomething()
} finally {
    tidyUp()
}"#, 0);

    /// detekt-cli 1.23.8 reports the finally blocks of `f` and `h`.
    #[test]
    fn detekt1_reports_unit_finally_blocks() {
        let code = r#"var count = false

fun f(b: Boolean): Unit = if (b) Unit else try {
    println()
} finally {
    println()
}

fun g(): Long = try {
    count = true
    1L
} finally {
    count = false
}

fun h(): Int = try {
    1
} finally {
    2
}
"#;
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_1x(super::provider(), "", code) else { return };
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(5, 3), (18, 3)]);
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code).unwrap();
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(18, 3)]);
    }
}

