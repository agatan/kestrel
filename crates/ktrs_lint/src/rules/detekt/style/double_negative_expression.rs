//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/DoubleNegativeExpression.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::psi::Psi;
use crate::rules::detekt::typed_util::*;
use ktrs_syntax::kind::SyntaxKind::*;

crate::simple_typed_rule!(
    DoubleNegativeExpression,
    "DoubleNegativeExpression",
    "style",
    "Expression with two or more calls of operator `not` could be simplified.",
    false,
    |ctx, sem, meta| {
        let t = ctx.tree;
        for kind in [
            PREFIX_EXPRESSION,
            DOT_QUALIFIED_EXPRESSION,
            SAFE_ACCESS_EXPRESSION,
        ] {
            for &e in ctx.nodes(kind) {
                if t.parent(e).is_some_and(|p| {
                    matches!(
                        t.kind(p),
                        PREFIX_EXPRESSION | DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
                    )
                }) {
                    continue;
                }
                let mut current = Some(e);
                let mut count = 0;
                while let Some(n) = current {
                    if count == 2 {
                        break;
                    }
                    match t.kind(n) {
                        PREFIX_EXPRESSION if t.operation_token(n) == Some(EXCL) => {
                            count += 1;
                            current = t.children(n).find(|c| {
                                t.kind(*c) != OPERATION_REFERENCE
                                    && crate::psi::is_expression(t.kind(*c))
                            });
                        }
                        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
                            if t.selector_expression(n)
                                .is_some_and(|c| is_calling(sem, c, &["kotlin.Boolean.not"])) =>
                        {
                            count += 1;
                            current = t.receiver_expression(n);
                        }
                        CALL_EXPRESSION if is_calling(sem, n, &["kotlin.Boolean.not"]) => {
                            count += 1;
                            current = None;
                        }
                        _ => break,
                    }
                }
                if count == 2 {
                    ctx.report(e, meta.description);
                }
            }
        }
    }
);

// Port of DoubleNegativeExpressionSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        case_1_not,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return b.not()
            }
        "###,
        0
    );
    typed_case!(
        case_2_not_not,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return b.not().not()
            }
        "###,
        1
    );
    typed_case!(
        case_3_not_not_not,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return b.not().not().not()
            }
        "###,
        1
    );
    typed_case!(
        case_4_exclamation,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return !b
            }
        "###,
        0
    );
    typed_case!(
        case_5_double_exclamation,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return !!b
            }
        "###,
        1
    );
    typed_case!(
        case_6_triple_exclamation,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return !!!b
            }
        "###,
        1
    );
    typed_case!(
        case_7_exclamation_not,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return !b.not()
            }
        "###,
        1
    );
    typed_case!(
        case_8_double_exclamation_not,
        "",
        r###"
            fun test(b: Boolean): Boolean {
                return !!b.not()
            }
        "###,
        1
    );
    typed_case!(
        case_9_implicit_receiver,
        "",
        r###"
            fun Boolean.test() {
                val x = !not()
                val y = not().not()
            }
        "###,
        2
    );
}
