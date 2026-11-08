//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/ImplicitDefaultLocale.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(ImplicitDefaultLocale, "ImplicitDefaultLocale", "potential-bugs", "Implicit default locale used for string processing. Consider using explicit locale.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(DOT_QUALIFIED_EXPRESSION).iter().chain(ctx.nodes(SAFE_ACCESS_EXPRESSION)) {
        // `getCalleeExpressionIfAny()?.text` must name a checked function.
        let callee = t.selector_expression(e).and_then(|s| if t.kind(s) == CALL_EXPRESSION { t.callee_expression(s) } else { Some(s) });
        if callee.map(|c| t.node_text(c)) != Some("format") {
            continue;
        }
        let Some(call) = sem.call(e).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { continue };
        if call.fq_name() != "kotlin.text.format" {
            continue;
        }
        let locale_first = call.symbol().value_parameters().first().is_some_and(|p| sem.ty(p.ty).is_class("java.util.Locale"));
        if locale_first {
            continue;
        }
        let text = t.node_text(e);
        ctx.report(e, format!("{text} uses implicitly default locale for string formatting."));
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/ImplicitDefaultLocaleSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_string_format_call_with_template_but_without_explicit_locale, "", r#"fun x() {
    String.format("%d", 1)
}"#, 1);
    typed_case!(reports_multiline_format_extension_call_with_elvis_arguments, "", r#"class H(val id: Int)
fun f(a: H?, b: H?): String {
    return "x: %s, y: %s".format(
        a?.id ?: "none",
        b?.id ?: "none",
    )
}"#, 1);
    typed_case!(does_not_report_string_format_call_with_explicit_locale, "", r#"import java.util.Locale
fun x() {
    String.format(Locale.US, "%d", 1)
}"#, 0);
    typed_case!(does_not_report_custom_string_format_call, "", r#"fun String.Companion.format(format: String, value: Int) = format + value.toString()

fun x() {
    String.format("%d", 1)
}"#, 0);
    typed_case!(reports_format_extension_call_with_template_but_without_explicit_locale, "", r#"fun x() {
    "%d".format(1)
}"#, 1);
    typed_case!(does_not_report_format_extension_call_with_explicit_locale, "", r#"import java.util.Locale
fun x() {
    "%d".format(Locale.US, 1)
}"#, 0);
    typed_case!(does_not_report_for_custom_format_extension_call, "", r#"fun String.format(value: Int): String {
    return value.toString()
}
fun x() {
    "%d".format(1)
}"#, 0);

}
