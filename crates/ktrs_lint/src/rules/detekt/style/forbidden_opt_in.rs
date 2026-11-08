//! Port of detekt ForbiddenOptIn (v2.0.0-alpha.6), Apache-2.0.
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::values_with_reason;
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "ForbiddenOptIn", rule_set: "style", description: "Using this opt-in is forbidden.", active_by_default: false, requires_types: true, autocorrect: false },
        create: |meta, config| Box::new(ForbiddenOptIn { meta: meta.clone(), markers: values_with_reason(meta, config, "markerClasses", &[]).into_iter().map(|v| (v.value, v.reason)).collect() }),
    }
}
struct ForbiddenOptIn { meta: RuleMeta, markers: Vec<(String, Option<String>)> }
impl Rule for ForbiddenOptIn {
    fn meta(&self) -> &RuleMeta { &self.meta }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &n in ctx.nodes(ANNOTATION_ENTRY) {
            let ty = t.children(n).find(|c| t.kind(*c) == CONSTRUCTOR_CALLEE)
                .and_then(|c| t.children(c).find(|c| t.kind(*c) == TYPE_REFERENCE))
                .and_then(|c| sem.type_reference(c));
            if !ty.is_some_and(|t| t.is_class("kotlin.OptIn")) { continue }
            let mut seen = std::collections::HashSet::new();
            for a in t.value_arguments(n) {
                let Some(e) = t.argument_expression(a).filter(|e| t.kind(*e) == CLASS_LITERAL_EXPRESSION) else { continue };
                let Some(r) = t.children(e).find(|c| crate::psi::is_expression(t.kind(*c))).filter(|r| t.kind(*r) == REFERENCE_EXPRESSION) else { continue };
                let name = t.node_text(r).trim_matches('`');
                if !seen.insert(name) { continue }
                if let Some((_, reason)) = self.markers.iter().rev().find(|(m, _)| m == name) {
                    ctx.report(n, match reason { Some(r) => format!("The opt-in `{name}` has been forbidden: {r}"), None => format!("The opt-in `{name}` has been forbidden in the detekt config.") });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
use crate::rules::detekt::test_util::{lint_typed_files, trim_indent, starts, messages};
const EXTRA: &str = r###"
    package annotations

    @RequiresOptIn(message = "This API is forbidden.")
    @Retention(AnnotationRetention.BINARY)
    @Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION)
    annotation class ForbiddenApi

    @RequiresOptIn(message = "This API is not allowed.")
    @Retention(AnnotationRetention.BINARY)
    @Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION)
    annotation class DoNotUseApi

    @RequiresOptIn(message = "This API is ok to be used.")
    @Retention(AnnotationRetention.BINARY)
    @Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION)
    annotation class AllowedApi
"###;
#[test]
fn case_1_should_not_report_violation_if_no_forbidden_opt_ins_are_used() {
let code = trim_indent(r###"
            import annotations.*

            @OptIn(AllowedApi::class)
            fun main() {}
        "###);
let issues = lint_typed_files(super::provider(), r###"markerClasses: [{value: ForbiddenApi}, {value: DoNotUseApi, reason: 'Do not use!'}]"###, &code, &[EXTRA]).expect("Kotlin stdlib required");
assert_eq!(issues.len(), 0, "{issues:#?}");
}
#[test]
fn case_2_should_report_single_forbidden_opt_in_without_a_stating_a_reason() {
let code = trim_indent(r###"
            import annotations.*

            @OptIn(ForbiddenApi::class)
            fun main() {}
        "###);
let issues = lint_typed_files(super::provider(), r###"markerClasses: [{value: ForbiddenApi}, {value: DoNotUseApi, reason: 'Do not use!'}]"###, &code, &[EXTRA]).expect("Kotlin stdlib required");
assert_eq!(issues.len(), 1, "{issues:#?}");
assert_eq!(starts(&issues), vec![(3, 1)]);
assert_eq!(messages(&issues), vec!["The opt-in `ForbiddenApi` has been forbidden in the detekt config."]);
}
#[test]
fn case_3_should_report_single_forbidden_opt_in_showing_the_reason() {
let code = trim_indent(r###"
            import annotations.*

            @OptIn(DoNotUseApi::class)
            fun main() {}
        "###);
let issues = lint_typed_files(super::provider(), r###"markerClasses: [{value: ForbiddenApi}, {value: DoNotUseApi, reason: 'Do not use!'}]"###, &code, &[EXTRA]).expect("Kotlin stdlib required");
assert_eq!(issues.len(), 1, "{issues:#?}");
assert_eq!(starts(&issues), vec![(3, 1)]);
assert_eq!(messages(&issues), vec!["The opt-in `DoNotUseApi` has been forbidden: Do not use!"]);
}
#[test]
fn case_4_should_report_multiple_forbidden_opt_ins() {
let code = trim_indent(r###"
            import annotations.*

            @OptIn(DoNotUseApi::class, AllowedApi::class, ForbiddenApi::class)
            fun main() {}
        "###);
let issues = lint_typed_files(super::provider(), r###"markerClasses: [{value: ForbiddenApi}, {value: DoNotUseApi, reason: 'Do not use!'}]"###, &code, &[EXTRA]).expect("Kotlin stdlib required");
assert_eq!(issues.len(), 2, "{issues:#?}");
}
#[test]
fn case_5_should_report_forbidden_opt_in_at_file_level() {
let code = trim_indent(r###"
            @file:OptIn(DoNotUseApi::class)

            import annotations.*

            fun main() {}
        "###);
let issues = lint_typed_files(super::provider(), r###"markerClasses: [{value: ForbiddenApi}, {value: DoNotUseApi, reason: 'Do not use!'}]"###, &code, &[EXTRA]).expect("Kotlin stdlib required");
assert_eq!(issues.len(), 1, "{issues:#?}");
assert_eq!(starts(&issues), vec![(1, 1)]);
}
}
