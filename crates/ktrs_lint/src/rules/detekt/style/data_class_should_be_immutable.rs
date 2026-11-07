//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/DataClassShouldBeImmutable.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DataClassShouldBeImmutable",
            rule_set: "style",
            description: "Data classes should mainly be immutable and should not have any side effects (To copy an object altering some of its properties use the copy function).",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(DataClassShouldBeImmutable { meta: meta.clone() }),
    }
}

struct DataClassShouldBeImmutable {
    meta: RuleMeta,
}

impl Rule for DataClassShouldBeImmutable {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if !t.is_data(class) {
                continue;
            }
            let class_name = t.name(class).unwrap_or("null");
            let parameters = t.value_parameters(class);
            let properties = t.class_body(class).map(|b| t.children_of_kind(b, PROPERTY).collect::<Vec<_>>()).unwrap_or_default();
            for element in parameters.into_iter().chain(properties) {
                if t.is_var(element) {
                    let message = format!(
                        "The data class {class_name} contains a mutable property. The offending property is called {}",
                        t.name(element).unwrap_or("null")
                    );
                    ctx.report(element, message);
                }
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/DataClassShouldBeImmutableSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_mutable_variable_in_primary_constructor() {
        assert_eq!(count("data class C(var i: Int)"), 1);
    }

    #[test]
    fn reports_mutable_property_in_class_body() {
        let code = r#"
            data class C(val i: Int) {
                var s: String? = null
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_mutable_private_property_in_class_body() {
        let code = r#"
            data class C(val i: Int) {
                var s: String = ""
                    private set
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_lateinit_property_in_class_body() {
        let code = r#"
            data class C(val i: Int) {
                lateinit var s: String
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_readonly_variable_in_primary_constructor() {
        assert_eq!(count("data class C(val i: Int)"), 0);
    }

    #[test]
    fn does_not_report_readonly_property_in_class_body() {
        let code = r#"
            data class C(val i: Int) {
                val s: String? = null
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_lazy_property_in_class_body() {
        let code = r#"
            data class C(val i: Int) {
                val s: String by lazy { "" }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_mutable_variables_in_non_data_classes() {
        let code = r#"
            class C(var i: Int) {
                val s: String by lazy { "" }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
