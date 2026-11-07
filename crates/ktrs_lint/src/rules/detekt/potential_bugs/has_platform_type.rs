//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/HasPlatformType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(HasPlatformType, "HasPlatformType", "potential-bugs", "Platform types must be declared explicitly in public APIs.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &d in ctx.nodes(FUN).iter().chain(ctx.nodes(PROPERTY)) {
        let implicit = match t.kind(d) {
            FUN => !t.is_local(d) && t.type_reference(d).is_none(),
            _ => !t.is_local(d) && t.type_reference(d).is_none(),
        };
        if !implicit {
            continue;
        }
        // `containingClassOrObject?.isLocal`.
        if t.containing_class_or_object(d).is_some_and(|c| t.is_local(c)) {
            continue;
        }
        let Some(sym) = sem.declaration(d) else { continue };
        if sym.info().visibility == ktrs_semantic::Visibility::Public && sym.return_type().is_some_and(|ty| ty.is_flexible()) {
            let kind = if t.kind(d) == FUN { "FUN" } else { "PROPERTY" };
            ctx.report(d, format!("{kind} has implicit platform type. Type must be declared explicitly."));
        }
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/HasPlatformTypeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_public_function_returns_expression_of_platform_type, "", r#"class Person {
    fun apiCall() = System.getProperty("propertyName")
}"#, 1);
    typed_case!(does_not_report_function_when_private, "", r#"class Person {
    private fun apiCall() = System.getProperty("propertyName")
}"#, 0);
    typed_case!(does_not_report_when_public_function_returns_expression_of_platform_type_and_type_explicitly_declared, "", r#"class Person {
    fun apiCall(): String = System.getProperty("propertyName")
}"#, 0);
    typed_case!(reports_when_property_initiated_with_platform_type, "", r#"class Person {
    val name = System.getProperty("name")
}"#, 1);
    typed_case!(does_not_report_property_when_private, "", r#"class Person {
    private val name = System.getProperty("name")
}"#, 0);
    typed_case!(does_not_report_when_property_initiated_with_platform_type_and_type_explicitly_declared, "", r#"class Person {
    val name: String = System.getProperty("name")
}"#, 0);

}
