//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnsafeCallOnNullableType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnsafeCallOnNullableType, "UnsafeCallOnNullableType", "potential-bugs", "Unsafe calls on nullable types detected. These calls will throw a NullPointerException in case the nullable value is null.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(POSTFIX_EXPRESSION) {
        if t.operation_token(e) != Some(EXCLEXCL) {
            continue;
        }
        let nullable = t.unary_base(e).and_then(|b| sem.expression_type(b)).is_some_and(|ty| ty.is_marked_nullable());
        if nullable {
            ctx.report(e, "Calling !! on a nullable type will throw a NullPointerException at runtime in case the value is null. It should be avoided.");
        }
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnsafeCallOnNullableTypeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_unsafe_call_on_nullable_type, "", r#"fun test(str: String?) {
    println(str!!.length)
}"#, 1);
    typed_case!(does_not_report_unsafe_call_on_platform_type, "", r#"import java.util.UUID

val version = UUID.randomUUID()!!"#, 0);
    typed_case!(does_not_report_safe_call_on_nullable_type, "", r#"fun test(str: String?) {
    println(str?.length)
}"#, 0);
    typed_case!(does_not_report_safe_call_in_combination_with_the_elvis_operator, "", r#"fun test(str: String?) {
    println(str?.length ?: 0)
}"#, 0);

}
