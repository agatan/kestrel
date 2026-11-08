//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/ElseCaseInsteadOfExhaustiveWhen.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ElseCaseInsteadOfExhaustiveWhen",
            rule_set: "potential-bugs",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(ElseCaseInsteadOfExhaustiveWhen {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct ElseCaseInsteadOfExhaustiveWhen {
    meta: RuleMeta,
    config: Config,
}
impl Rule for ElseCaseInsteadOfExhaustiveWhen {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let ignored = config.str_list_or("ignoredSubjectTypes", &[]);
        for &w in ctx.nodes(WHEN) {
            if !t
                .children(w)
                .filter(|n| t.kind(*n) == WHEN_ENTRY)
                .any(|n| t.children(n).any(|c| t.kind(c) == ELSE_KEYWORD))
            {
                continue;
            }
            let subject = t.children(w).find(|n| {
                !matches!(
                    t.kind(*n),
                    WHEN_KEYWORD
                        | LPAR
                        | RPAR
                        | LBRACE
                        | RBRACE
                        | WHEN_ENTRY
                        | WHITE_SPACE
                        | EOL_COMMENT
                        | BLOCK_COMMENT
                )
            });
            let Some(ty) = subject.and_then(|s| sem.expression_type(s)) else {
                continue;
            };
            if ty.fq_name().is_some_and(|f| ignored.contains(&f)) {
                continue;
            }
            let class = ty.class_symbol().map(|s| s.info());
            let label = if class
                .as_ref()
                .is_some_and(|i| i.kind == ktrs_semantic::SymbolKind::EnumClass)
            {
                "enum class"
            } else if class.as_ref().is_some_and(|i| {
                i.modality == ktrs_semantic::Modality::Sealed && !i.modifiers.is_expect
            }) {
                "sealed class"
            } else if ty.is_boolean() {
                "boolean"
            } else {
                continue;
            };
            ctx.report(
                w,
                format!("When expression with {label} subject should not contain an `else` case."),
            );
        }
    }
}

const DESCRIPTION: &str =
    "A `when` expression that has an exhaustive set of cases should not contain an `else` case.";

// Ported from upstream ElseCaseInsteadOfExhaustiveWhenSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        reports_when_enum_when_expression_used_as_statement_contains_else_case,
        "",
        r##"
                enum class Color {
                    RED,
                    GREEN,
                    BLUE
                }
                
                fun whenOnEnumFail(c: Color) {
                    when (c) {
                        Color.BLUE -> {}
                        Color.GREEN -> {}
                        else -> {}
                    }
                }
            "##,
        1
    );
    typed_case!(
        reports_when_enum_when_expression_contains_else_case,
        "",
        r##"
                enum class Color {
                    RED,
                    GREEN,
                    BLUE
                }
                
                fun whenOnEnumFail(c: Color) {
                    val x = when (c) {
                        Color.BLUE -> 1
                        Color.GREEN -> 2
                        else -> 100
                    }
                }
            "##,
        1
    );
    typed_case!(
        does_not_report_when_enum_when_expression_does_not_contain_else_case,
        "",
        r##"
                enum class Color {
                    RED,
                    GREEN,
                    BLUE
                }
                
                fun whenOnEnumPassA(c: Color) {
                    when (c) {
                        Color.BLUE -> {}
                        Color.GREEN -> {}
                        Color.RED -> {}
                    }
                
                    val x = when (c) {
                        Color.BLUE -> 1
                        Color.GREEN -> 2
                        Color.RED -> 3
                    }
                }
                
                fun whenOnEnumPassB(c: Color) {
                    when (c) {
                        Color.BLUE -> {}
                        Color.GREEN -> {}
                    }
                }
            "##,
        0
    );
    typed_case!(
        reports_when_sealed_when_expression_used_as_statement_contains_else_case,
        "",
        r##"
                sealed class Variant {
                    object VariantA : Variant()
                    class VariantB : Variant()
                    object VariantC : Variant()
                }
                
                fun whenOnSealedFail(v: Variant) {
                    when (v) {
                        is Variant.VariantA -> {}
                        is Variant.VariantB -> {}
                        else -> {}
                    }
                }
            "##,
        1
    );
    typed_case!(
        reports_when_sealed_when_expression_contains_else_case,
        "",
        r##"
                sealed class Variant {
                    object VariantA : Variant()
                    class VariantB : Variant()
                    object VariantC : Variant()
                }
                
                fun whenOnSealedFail(v: Variant) {
                    val x = when (v) {
                        is Variant.VariantA -> "a"
                        is Variant.VariantB -> "b"
                        else -> "other"
                    }
                }
            "##,
        1
    );
    typed_case!(
        does_not_report_when_sealed_when_expression_does_not_contain_else_case,
        "",
        r##"
                sealed class Variant {
                    object VariantA : Variant()
                    class VariantB : Variant()
                    object VariantC : Variant()
                }
                
                fun whenOnSealedPass(v: Variant) {
                    when (v) {
                        is Variant.VariantA -> {}
                        is Variant.VariantB -> {}
                    }
                }
            "##,
        0
    );
    typed_case!(
        does_not_report_if_when_contains_else_case_for_ignored_enum_subject_type,
        "ignoredSubjectTypes: [\"com.example.Color\"]",
        r##"
                package com.example
                
                enum class Color {
                    RED,
                    GREEN,
                    BLUE
                }
                
                fun whenOnEnumPasses(c: Color) {
                    when (c) {
                        Color.BLUE -> {}
                        Color.GREEN -> {}
                        else -> {}
                    }
                }
            "##,
        0
    );
    typed_case!(
        does_not_report_if_when_contains_else_case_for_ignored_sealed_subject_type,
        "ignoredSubjectTypes: [\"com.example.Variant\"]",
        r##"
                package com.example
                
                sealed class Variant {
                    object VariantA : Variant()
                    class VariantB : Variant()
                    object VariantC : Variant()
                }
                
                fun whenOnSealedPasses(v: Variant) {
                    when (v) {
                        is Variant.VariantA -> {}
                        is Variant.VariantB -> {}
                        else -> {}
                    }
                }
            "##,
        0
    );
    typed_case!(
        reports_if_when_contains_else_case_for_non_ignored_enum_subject_type,
        "ignoredSubjectTypes: [\"com.example.Class\"]",
        r##"
                package com.example
                
                enum class Color {
                    RED,
                    GREEN,
                    BLUE
                }
                
                fun whenOnEnumFails(c: Color) {
                    when (c) {
                        Color.BLUE -> {}
                        Color.GREEN -> {}
                        else -> {}
                    }
                }
            "##,
        1
    );
    typed_case!(
        reports_if_when_contains_else_case_for_non_ignored_sealed_subject_type,
        "ignoredSubjectTypes: [\"com.example.Class\"]",
        r##"
                package com.example
                
                sealed class Variant {
                    object VariantA : Variant()
                    class VariantB : Variant()
                    object VariantC : Variant()
                }
                
                fun whenOnSealedPasses(v: Variant) {
                    when (v) {
                        is Variant.VariantA -> {}
                        is Variant.VariantB -> {}
                        else -> {}
                    }
                }
            "##,
        1
    );
    typed_case!(
        does_not_report_when_expect_sealed_when_expression_used_as_statement_contains_else_case,
        "",
        r##"
                expect sealed class Variant {
                    class VariantA : Variant
                    class VariantB : Variant
                    class VariantC : Variant
                }
                
                fun whenOnSealedFail(v: Variant) {
                    when (v) {
                        is Variant.VariantA -> {}
                        is Variant.VariantB -> {}
                        else -> {}
                    }
                }
            "##,
        0
    );
    typed_case!(
        does_not_report_when_expect_sealed_when_expression_contains_else_case,
        "",
        r##"
                expect sealed class Variant {
                    class VariantA : Variant
                    class VariantB : Variant
                    class VariantC : Variant
                }
                
                fun whenOnSealedFail(v: Variant) {
                    val x = when (v) {
                        is Variant.VariantA -> "a"
                        is Variant.VariantB -> "b"
                        else -> "other"
                    }
                }
            "##,
        0
    );
    typed_case!(
        reports_when_boolean_when_expression_used_as_statement_contains_else_case,
        "",
        r##"
                fun whenOnBooleanFail(b: Boolean) {
                    when (b) {
                        true -> {}
                        else -> {}
                    }
                }
            "##,
        1
    );
    typed_case!(
        reports_when_nullable_boolean_when_expression_contains_else_case,
        "",
        r##"
                fun whenOnNullableBooleanFail(b: Boolean?) {
                    val x = when (b) {
                        true -> 1
                        false -> 2
                        else -> 100
                    }
                }
            "##,
        1
    );
    typed_case!(
        does_not_report_when_boolean_when_expression_does_not_contain_else_case,
        "",
        r##"
                fun whenOnBooleanPassA(b: Boolean) {
                    when (b) {
                        true -> {}
                        false -> {}
                    }
                
                    val x = when (b) {
                        true -> 1
                        false -> 2
                    }
                }
            "##,
        0
    );
    typed_case!(
        does_not_report_when_nullable_boolean_when_expression_does_not_contain_else_case,
        "",
        r##"
                fun whenOnNullableBooleanPassA(b: Boolean?) {
                    when (b) {
                        true -> {}
                        false -> {}
                        null -> {}
                    }
                
                    val x = when (b) {
                        true -> 1
                        false -> 2
                        null -> 100
                    }
                }
            "##,
        0
    );
    typed_case!(
        does_not_report_when_else_case_is_used_for_non_enum_or_sealed_when_expression,
        "",
        r##"
                fun whenChecks() {
                    val x = 3
                    val s = "3"
                
                    when (x) {
                        0, 1 -> print("x == 0 or x == 1")
                        else -> print("otherwise")
                    }
                
                    when (x) {
                        Integer.parseInt(s) -> print("s encodes x")
                        else -> print("s does not encode x")
                    }
                
                    when (x) {
                        in 1..10 -> print("x is in the range")
                        !in 10..20 -> print("x is outside the range")
                        else -> print("none of the above")
                    }
                
                    val y = when(s) {
                        is String -> s.startsWith("prefix")
                        else -> false
                    }
                
                    when {
                        x.equals(s) -> print("x equals s")
                        x.plus(3) == 4 -> print("x is 1")
                        else -> print("x is funny")
                    }
                }
            "##,
        0
    );
}
