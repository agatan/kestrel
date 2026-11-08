//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/CastNullableToNonNullableType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CastNullableToNonNullableType",
            rule_set: "potential-bugs",
            description: "Nullable type to non-null type cast is found. Consider using two assertions, `null` assertions and type cast",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(CastNullableToNonNullableType { meta: meta.clone(), ignore_platform_types: config.bool_or("ignorePlatformTypes", true) }),
    }
}

struct CastNullableToNonNullableType {
    meta: RuleMeta,
    ignore_platform_types: bool,
}

impl Rule for CastNullableToNonNullableType {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(BINARY_WITH_TYPE) {
            let Some(op) = t.operation_reference(e) else { continue };
            if t.operation_token(e) != Some(AS_KEYWORD) {
                continue;
            }
            let Some(left) = t.binary_left(e) else { continue };
            if t.node_text(left) == "null" {
                continue;
            }
            let Some(type_ref) = t.first_child_of_kind(e, TYPE_REFERENCE) else { continue };
            if sem.type_reference(type_ref).is_none_or(|ty| ty.can_be_null()) {
                continue;
            }
            if !is_nullable_expression(t, sem, left, !self.ignore_platform_types) {
                continue;
            }
            let message = format!(
                "Use separate `null` assertion and type cast like ('({} ?: error(\"null assertion message\")) as {}') instead of '{}'.",
                t.node_text(left),
                t.node_text(type_ref),
                t.node_text(e)
            );
            ctx.report(op, message);
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/CastNullableToNonNullableTypeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_starts!(reports_casting_nullable_type_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    val x = bar as String
}"#, [(2, 17)]);
    typed_starts!(reports_casting_nullable_value_returned_from_a_function_call_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    bar() as Int
}

fun bar(): Int? {
    return null
}"#, [(2, 11)]);
    typed_case!(does_not_report_casting_of_platform_type_to_nonnullable_type_when_ignoreplatformtypes_by_default, "", r#"class Foo {
    fun test() {
        // getSimpleName() is not annotated with nullability information in the JDK, so compiler treats
        // it as a platform type with unknown nullability.
        val y = javaClass.simpleName as String
    }
}"#, 0);
    typed_case!(does_not_report_casting_of_platform_type_to_nonnullable_type_when_ignoreplatformtypes_is_true, "ignorePlatformTypes: true", r#"class Foo {
    fun test() {
        // getSimpleName() is not annotated with nullability information in the JDK, so compiler treats
        // it as a platform type with unknown nullability.
        val y = javaClass.simpleName as String
    }
}"#, 0);
    typed_case!(reports_casting_of_platform_type_to_nonnullable_type_when_ignoreplatformtypes_is_false, "ignorePlatformTypes: false", r#"class Foo {
    fun test() {
        // getSimpleName() is not annotated with nullability information in the JDK, so compiler treats
        // it as a platform type with unknown nullability.
        val y = javaClass.simpleName as String
    }
}"#, 1);
    typed_case!(does_not_report_unnecessary_safe_check_chain_to_nonnullable_type, "", r#"class Foo {
    fun test() {
        val z = 1?.and(2) as Int
    }
}"#, 0);
    typed_case!(does_not_report_casting_of_nullable_type_to_nonnullable_expression_with_assertion_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    val x = (bar ?: error("null assertion message")) as String
}"#, 0);
    typed_case!(does_not_report_casting_of_nullable_type_to_nonnullable_expression_with_assertion_to_nonnullable_type_2, "", r#"fun foo(bar: Any?) {
    val x = bar!! as String
}"#, 0);
    typed_case!(does_not_report_casting_of_nonnullable_type_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    val x = bar as String?
}"#, 0);
    typed_case!(does_not_report_safe_casting_of_nullable_type_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    val x = bar as? String
}"#, 0);
    typed_case!(does_not_report_as_compile_error_will_happen_when_null_to_nonnullable_type, "", r#"fun foo(bar: Any?) {
    val x = null as String
}"#, 0);
    typed_case!(does_not_report_when_value_is_casted_to_nullable_type_parameter, "", r#"fun <T> combine(
    value: T,
    array: List<*>,
) {
    array[0] as T
}"#, 0);
    typed_case!(does_report_when_value_is_casted_to_non_nullable_type_parameter, "", r#"fun <T: Any> combine(
    value: T,
    array: List<*>,
) {
    array[0] as T
}"#, 1);

}
