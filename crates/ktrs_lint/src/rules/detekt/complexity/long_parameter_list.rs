//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/LongParameterList.kt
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
            id: "LongParameterList",
            rule_set: "complexity",
            description: "The more parameters a function has the more complex it is. Long parameter lists are often used to control complex algorithms and violate the Single Responsibility Principle. Prefer functions with short parameter lists.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(LongParameterList {
                meta: meta.clone(),
                allowed_function_parameters: config.int_or("allowedFunctionParameters", 5),
                allowed_constructor_parameters: config.int_or("allowedConstructorParameters", 6),
                ignore_default_parameters: config.bool_or("ignoreDefaultParameters", false),
                ignore_data_classes: config.bool_or("ignoreDataClasses", true),
                ignore_annotated_parameter: config
                    .str_list_or("ignoreAnnotatedParameter", &[])
                    .iter()
                    .map(|s| regex::Regex::new(&s.replace('.', "\\.").replace('*', ".*")).unwrap_or_else(|e| crate::rules::detekt::common::invalid_config(meta, "ignoreAnnotatedParameter", e)))
                    .collect(),
            })
        },
    }
}

struct LongParameterList {
    meta: RuleMeta,
    allowed_function_parameters: i64,
    allowed_constructor_parameters: i64,
    ignore_default_parameters: bool,
    ignore_data_classes: bool,
    ignore_annotated_parameter: Vec<regex::Regex>,
}

impl Rule for LongParameterList {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let sem = ctx.semantic();
        let t = ctx.tree;
        let excluder = AnnotationExcluder::new(t, &self.ignore_annotated_parameter);
        let mut found = Vec::new();
        for &f in ctx.nodes(FUN) {
            let name = t.name(f).unwrap_or("<no name provided>");
            self.check_function(t, sem, &excluder, f, self.allowed_function_parameters, &format!("function {name}"), &mut found);
        }
        let mut constructors: Vec<_> = ctx.nodes(PRIMARY_CONSTRUCTOR).iter().chain(ctx.nodes(SECONDARY_CONSTRUCTOR)).copied().collect();
        constructors.sort();
        for c in constructors {
            let owner = t.strict_parent_of_kinds(c, &[CLASS, OBJECT_DECLARATION]);
            if owner.is_some_and(|o| t.kind(o) == CLASS && self.ignore_data_classes && t.is_data(o)) {
                continue;
            }
            self.check_function(t, sem, &excluder, c, self.allowed_constructor_parameters, "constructor", &mut found);
        }
        for (node, start, end, message) in found {
            ctx.report_range(node, start, end, message);
        }
    }
}

impl LongParameterList {
    #[allow(clippy::too_many_arguments)]
    fn check_function(
        &self,
        t: &ktrs_syntax::SyntaxTree,
        sem: Option<ktrs_semantic::Semantic<'_>>,
        excluder: &AnnotationExcluder<'_>,
        function: ktrs_syntax::NodeId,
        maximum: i64,
        identifier: &str,
        found: &mut Vec<(ktrs_syntax::NodeId, u32, u32, String)>,
    ) {
        if t.is_override(function) {
            return;
        }
        let Some(list) = t.first_child_of_kind(function, VALUE_PARAMETER_LIST) else { return };
        let params: Vec<_> = t.children(list).filter(|c| t.kind(*c) == VALUE_PARAMETER).collect();
        let counted: Vec<_> = params.iter().filter(|p| !excluder.should_exclude(t, sem, **p)).collect();
        let number = if self.ignore_default_parameters { counted.iter().filter(|p| t.default_value(***p).is_none()).count() } else { counted.len() } as i64;
        if number > maximum {
            let print = params
                .iter()
                .map(|p| format!("{}: {}", t.name(*p).unwrap_or("<no name provided>"), t.type_reference(*p).map(|r| t.node_text(r)).unwrap_or("null")))
                .collect::<Vec<_>>()
                .join(", ");
            let n = t.node(list);
            found.push((function, n.start, n.end, format!("The {identifier}({print}) has too many parameters. The current maximum allowed parameters are {maximum}.")));
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/LongParameterListSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_function_parameter_list_that_has_exactly_the_allowed_amount, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"fun long(a: Int, b: Int) {}"#, 0);
    typed_case!(reports_too_long_parameter_list, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"fun long(a: Int, b: Int, c: Int) {}"#, 1);
    typed_case!(does_not_report_short_parameter_list, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"fun long(a: Int) {}"#, 0);
    typed_case!(reports_too_long_parameter_list_event_for_parameters_with_defaults, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"fun long(a: Int, b: Int = 1, c: Int) {}"#, 1);
    typed_case!(does_not_report_long_parameter_list_if_parameters_with_defaults_should_be_ignored, "ignoreDefaultParameters: true", r#"fun long(a: Int, b: Int, c: Int = 2) {}"#, 0);
    typed_case!(reports_too_long_parameter_list_for_primary_constructors, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"class LongCtor(a: Int, b: Int, c: Int)"#, 1);
    typed_case!(does_not_report_short_parameter_list_for_primary_constructors, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"class LongCtor(a: Int)"#, 0);
    typed_case!(reports_too_long_parameter_list_for_secondary_constructors, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"class LongCtor() { constructor(a: Int, b: Int, c: Int) : this() }"#, 1);
    typed_case!(does_not_report_short_parameter_list_for_secondary_constructors, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"class LongCtor() { constructor(a: Int) : this() }"#, 0);
    typed_case!(reports_long_parameter_list_if_custom_threshold_is_set, "allowedConstructorParameters: 1", r#"class LongCtor(a: Int, b: Int)"#, 1);
    typed_case!(does_not_report_constructor_parameter_list_that_has_exactly_the_allowed_amount, "allowedFunctionParameters: 2\nallowedConstructorParameters: 2", r#"data class Data(val a: Int, val b: Int)"#, 0);
    typed_case!(does_not_report_long_parameter_list_for_constructors_of_data_classes_if_asked, "ignoreDataClasses: true\nconstructorThreshold: 1", r#"data class Data(val a: Int)"#, 0);
    typed_case!(reports_long_parameter_list_for_constructors_if_constructor_parameters_are_annotated_with_annotation_that_is_not_ignored, "ignoreAnnotatedParameter: ['Generated', 'kotlin.Deprecated', 'kotlin.jvm.JvmName', 'kotlin.Suppress']\nallowedFunctionParameters: 1\nallowedConstructorParameters: 1", r#"@Target(AnnotationTarget.VALUE_PARAMETER)
annotation class CustomAnnotation

class Data constructor(@CustomAnnotation val a: Int, @CustomAnnotation val b: Int)"#, 1);
    typed_case!(reports_long_parameter_list_for_functions_if_enough_function_parameters_are_annotated_with_annotation_that_is_not_ignored, "ignoreAnnotatedParameter: ['Generated', 'kotlin.Deprecated', 'kotlin.jvm.JvmName', 'kotlin.Suppress']\nallowedFunctionParameters: 1\nallowedConstructorParameters: 1", r#"@Target(AnnotationTarget.VALUE_PARAMETER)
annotation class CustomAnnotation

class Data { fun foo(@CustomAnnotation a: Int, @CustomAnnotation b: Int) {} }"#, 1);
    typed_case!(does_not_report_long_parameter_list_for_constructors_if_enough_constructor_parameters_are_annotated_with_ignored_annotation, "ignoreAnnotatedParameter: ['Generated', 'kotlin.Deprecated', 'kotlin.jvm.JvmName', 'kotlin.Suppress']\nallowedFunctionParameters: 1\nallowedConstructorParameters: 1", r#"class Data constructor(@kotlin.Suppress("") val a: Int)"#, 0);
    typed_case!(does_not_report_long_parameter_list_for_functions_if_enough_function_parameters_are_annotated_with_ignored_annotation, "ignoreAnnotatedParameter: ['Generated', 'kotlin.Deprecated', 'kotlin.jvm.JvmName', 'kotlin.Suppress']\nallowedFunctionParameters: 1\nallowedConstructorParameters: 1", r#"class Data {
    fun foo(@kotlin.Suppress("") a: Int) {}
}"#, 0);
    /// Start and end (line, column) of the single finding.
    fn location(config: &str, code: &str) -> Option<((u32, u32), (u32, u32))> {
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), config, &crate::rules::detekt::test_util::trim_indent(code))?;
        assert_eq!(issues.len(), 1);
        Some(((issues[0].line, issues[0].column), (issues[0].end_line, issues[0].end_column)))
    }

    #[test]
    fn does_not_include_the_params_in_primary_ctor() {
        let Some(l) = location("allowedConstructorParameters: 1", "class LongCtor(a: Int, b: Int)") else { return };
        assert_eq!(l, ((1, 15), (1, 31)));
    }

    #[test]
    fn does_not_include_the_params_in_secondary_ctor() {
        let Some(l) = location("allowedConstructorParameters: 1", "class LongCtor {\n    constructor(a: Int, b: Int)\n}") else { return };
        assert_eq!(l, ((2, 16), (2, 32)));
    }

    #[test]
    fn does_not_include_the_params_in_class_function() {
        let Some(l) = location("allowedFunctionParameters: 1", "class LongCtor {\n    fun a(a: Int, b: Int) = a + b\n}") else { return };
        assert_eq!(l, ((2, 10), (2, 26)));
    }

    #[test]
    fn does_not_include_the_params_in_top_level_function() {
        let Some(l) = location("allowedFunctionParameters: 1", "fun a(a: Int, b: Int) = a + b") else { return };
        assert_eq!(l, ((1, 6), (1, 22)));
    }
}
