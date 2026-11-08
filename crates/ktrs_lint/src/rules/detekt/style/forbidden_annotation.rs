//! Port of detekt ForbiddenAnnotation (v2.0.0-alpha.6), Apache-2.0.
use crate::psi::is_expression;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::values_with_reason;
use ktrs_syntax::{NodeId, kind::SyntaxKind::*};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "ForbiddenAnnotation", rule_set: "style", description: "Avoid using this annotation.", active_by_default: false, requires_types: true, autocorrect: false },
        create: |meta, config| Box::new(ForbiddenAnnotation {
            meta: meta.clone(),
            annotations: values_with_reason(meta, config, "annotations", &[
                ("java.lang.SuppressWarnings", Some("it is a java annotation. Use `Suppress` instead.")),
                ("java.lang.Deprecated", Some("it is a java annotation. Use `kotlin.Deprecated` instead.")),
                ("java.lang.annotation.Documented", Some("it is a java annotation. Use `kotlin.annotation.MustBeDocumented` instead.")),
                ("java.lang.annotation.Target", Some("it is a java annotation. Use `kotlin.annotation.Target` instead.")),
                ("java.lang.annotation.Retention", Some("it is a java annotation. Use `kotlin.annotation.Retention` instead.")),
                ("java.lang.annotation.Repeatable", Some("it is a java annotation. Use `kotlin.annotation.Repeatable` instead.")),
            ]).into_iter().map(|v| (v.value, v.reason)).collect(),
        }),
    }
}
struct ForbiddenAnnotation { meta: RuleMeta, annotations: Vec<(String, Option<String>)> }
impl Rule for ForbiddenAnnotation {
    fn meta(&self) -> &RuleMeta { &self.meta }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for n in t.descendants(NodeId::ROOT) {
            let ty = if t.kind(n) == ANNOTATION_ENTRY {
                t.children(n).find(|c| t.kind(*c) == CONSTRUCTOR_CALLEE)
                    .and_then(|c| t.children(c).find(|c| t.kind(*c) == TYPE_REFERENCE))
                    .and_then(|c| sem.type_reference(c))
            } else if is_expression(t.kind(n)) { sem.expression_type(n) } else { None };
            let Some(fq) = ty.and_then(|ty| ty.fq_name()) else { continue };
            if let Some((name, reason)) = self.annotations.iter().rev().find(|(name, _)| *name == fq) {
                let message = match reason {
                    Some(r) => format!("The annotation `{name}` has been forbidden: {r}"),
                    None => format!("The annotation `{name}` has been forbidden in the detekt config."),
                };
                let end = t.children(n).find(|c| !t.kind(*c).is_token()).map_or(t.node(n).end, |c| t.node(c).end);
                ctx.report_range(n, t.node(n).start, end, message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
use crate::typed_case;
typed_case!(case_1_should_report_suppresswarnings_usages_by_default, "", r###"
            @SuppressWarnings("unused")
            fun main() {}
        "###, 1);
typed_case!(case_2_should_report_annotations_from_java_lang_annotation_package_by_default, "", r###"
            import java.lang.annotation.Retention
            import java.lang.annotation.Documented
            import java.lang.annotation.Target
            import java.lang.annotation.Repeatable
            import java.lang.annotation.RetentionPolicy
            import java.lang.annotation.ElementType
            import java.lang.Deprecated
            @Deprecated
            @Documented
            @Retention(RetentionPolicy.RUNTIME)
            @Target(ElementType.TYPE)
            @Repeatable(value = SomeClass::class)
            annotation class SomeClass(val value: Array<SomeClass>)
        "###, 5);
typed_case!(case_3_should_report_nothing_when_annotations_do_not_match, "annotations: [kotlin.jvm.Transient]", r###"
            @SuppressWarnings("unused")
            fun main() {}
        "###, 0);
typed_case!(case_4_should_report_annotation_call_when_the_fully_qualified_name_is_used, "annotations: [java.lang.SuppressWarnings]", r###"
            @java.lang.SuppressWarnings("unused")
            fun main() {}
        "###, 1);
typed_case!(case_5_should_report_multiple_different_annotations, "annotations: [java.lang.SuppressWarnings, kotlin.jvm.Transient, kotlin.jvm.Volatile]", r###"
            @SuppressWarnings("unused")
            data class SomeClass(
                @Transient
                @Volatile
                var transient: String? = null
            )
        "###, 3);
typed_case!(case_6_should_report_annotation_on_class, "annotations: [java.lang.SuppressWarnings]", r###"
            @SuppressWarnings("unused")
            class SomeClass
        "###, 1);
typed_case!(case_7_should_report_annotation_on_method, "annotations: [java.lang.SuppressWarnings]", r###"
            class SomeClass {
                @SuppressWarnings("unused")
                fun someMethod(){}
            }
        "###, 1);
typed_case!(case_8_should_report_annotation_on_field, "annotations: [java.lang.SuppressWarnings]", r###"
            class SomeClass {
                @SuppressWarnings("unused")
                val someField: String = "lalala"
            }
        "###, 1);
typed_case!(case_9_should_report_annotation_on_function_parameter, "annotations: [java.lang.SuppressWarnings]", r###"
            fun main(@SuppressWarnings("unused") args: Array<String>){}
        "###, 1);
typed_case!(case_10_should_report_annotation_on_constructor, "annotations: [java.lang.SuppressWarnings]", r###"
            class SomeClass {
                @SuppressWarnings("unused")
                constructor(s: String)
                constructor(t: Int)
            }
        "###, 1);
typed_case!(case_11_should_report_annotation_on_local_variable, "annotations: [java.lang.SuppressWarnings]", r###"
            fun some(): Int {
                @SuppressWarnings("unused")
                val q = "1234"
                return 10
            }
        "###, 1);
typed_case!(case_12_should_report_nested_annotations, "annotations: [kotlin.ReplaceWith]", r###"
            import kotlin.Deprecated
            @Deprecated(message = "unused", replaceWith = ReplaceWith("bar"))
            fun foo() = "1234"
        "###, 1);
typed_case!(case_13_should_report_aliased_annotations, "", r###"
            typealias Doc = java.lang.annotation.Documented
            @Doc
            annotation class AnnotationClass
        "###, 1);
typed_case!(case_14_should_report_annotations_for_expressions, "annotations: [kotlin.Suppress]", r###"
            val x = 0 + @Suppress("UnnecessaryParentheses") (((1)+(2))) + 3
        "###, 1);
typed_case!(case_15_should_report_annotations_for_blocks, "annotations: [kotlin.Suppress]", r###"
            fun f(list: List<String>) {
                list.map @Suppress("x") { it.length }
            }
        "###, 1);
}
