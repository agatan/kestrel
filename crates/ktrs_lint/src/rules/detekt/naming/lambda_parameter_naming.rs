//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/LambdaParameterNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LambdaParameterNaming",
            rule_set: "naming",
            description: "Lambda parameter names should follow the naming convention set in detekt's configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(LambdaParameterNaming {
                parameter_pattern: regex(meta, config, "parameterPattern", "[a-z][A-Za-z0-9]*|_"),
                meta: meta.clone(),
            })
        },
    }
}

struct LambdaParameterNaming {
    meta: RuleMeta,
    parameter_pattern: JavaRegex,
}

impl LambdaParameterNaming {
    /// Checks the name identifier of `declaration` (a parameter or destructuring entry); the
    /// finding covers the identifier and is attached to the declaration.
    fn check_name(&self, ctx: &mut FileContext<'_>, declaration: NodeId) {
        let t = ctx.tree;
        let Some(ident) = t.name_identifier(declaration) else { return };
        // `nameIdentifier.text`: backticks are kept.
        if !self.parameter_pattern.matches(t.node_text(ident)) {
            let n = t.node(ident);
            let message = format!("Lambda parameter names should match the pattern: {}", self.parameter_pattern.as_str());
            ctx.report_range(declaration, n.start, n.end, message);
        }
    }
}

impl Rule for LambdaParameterNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &lambda in ctx.nodes(LAMBDA_EXPRESSION) {
            for param in t.value_parameters(lambda) {
                match t.first_child_of_kind(param, DESTRUCTURING_DECLARATION) {
                    Some(destructuring) => {
                        for entry in t.children_of_kind(destructuring, DESTRUCTURING_DECLARATION_ENTRY) {
                            self.check_name(ctx, entry);
                        }
                    }
                    None => self.check_name(ctx, param),
                }
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/LambdaParameterNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, reported_texts, trim_indent};

    fn texts(code: &str) -> Vec<String> {
        let code = trim_indent(code);
        let findings = lint(super::provider(), &code);
        reported_texts(&findings, &code).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn reports_no_supported_parameter_names() {
        let code = "val a: (String) -> Unit = { HELLO_THERE -> Unit }";
        assert_eq!(texts(code), ["HELLO_THERE"]);
        assert_eq!(messages(&lint(super::provider(), code)), ["Lambda parameter names should match the pattern: [a-z][A-Za-z0-9]*|_"]);
    }

    #[test]
    fn reports_no_supported_parameter_names_when_there_are_multiple() {
        assert_eq!(texts("val a: (String, Int) -> Unit = { HI, HELLO_THERE -> Unit }"), ["HI", "HELLO_THERE"]);
    }

    #[test]
    fn doesnt_report_a_valid_parameter() {
        assert!(texts("val a: (String) -> Unit = { helloThere -> Unit }").is_empty());
    }

    #[test]
    fn doesnt_report_a_valid_parameter_when_define_type() {
        assert!(texts("val a = { helloThere: String -> Unit }").is_empty());
    }

    #[test]
    fn doesnt_report_underscore() {
        assert!(texts("val a: (String) -> Unit = { _ -> Unit }").is_empty());
    }

    #[test]
    fn doesnt_report_by_using_implicit_name() {
        assert!(texts("val a: (String) -> Unit = { Unit }").is_empty());
    }

    #[test]
    fn doesnt_report_if_there_arent_parameters() {
        assert!(texts("val a: () -> Unit = { Unit }").is_empty());
    }

    #[test]
    fn reports_no_supported_destructuring_parameter_names() {
        let code = r#"
            data class Bar(val a: String)
            val a: (Bar) -> Unit = { (HELLO_THERE) -> Unit }
        "#;
        assert_eq!(texts(code), ["HELLO_THERE"]);
    }

    #[test]
    fn reports_no_supported_destructuring_parameter_names_when_there_are_multiple() {
        let code = r#"
            data class Bar(val a: String, val b: String)
            val a: (Bar) -> Unit = { (HI, HELLO_THERE) -> Unit }
        "#;
        assert_eq!(texts(code), ["HI", "HELLO_THERE"]);
    }

    #[test]
    fn doesnt_report_valid_destructuring_parameters() {
        let code = r#"
            data class Bar(val a: String, val b: String)
            val a: (Bar) -> Unit = { (a, b) -> Unit }
        "#;
        assert!(texts(code).is_empty());
    }

    #[test]
    fn doesnt_report_valid_destructuring_parameters_when_define_type() {
        let code = r#"
            data class Bar(val a: String, val b: String)
            val a: (Bar) -> Unit = { (a: String, b) -> Unit }
        "#;
        assert!(texts(code).is_empty());
    }

    #[test]
    fn doesnt_report_valid_destructuring_parameters_using_underscore() {
        let code = r#"
            data class Bar(val a: String, val b: String)
            val a: (Bar) -> Unit = { (_, b) -> Unit }
        "#;
        assert!(texts(code).is_empty());
    }

    #[test]
    fn doesnt_report_invalid_class_constructor_parameters() {
        assert!(texts("data class C(val _invalid: String)").is_empty());
    }

    #[test]
    fn doesnt_report_invalid_function_parameters() {
        assert!(texts("fun f(_invalid: String) = Unit").is_empty());
    }
}
