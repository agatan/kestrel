//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/SwallowedException.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util::{catch_body, catch_parameter, is_allowed_exception_name, nodes_in, thrown_expression};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

const DESCRIPTION: &str = "The caught exception is swallowed. The original exception could be lost.";

pub const EXCEPTIONS_IGNORED_BY_DEFAULT: &[&str] =
    &["InterruptedException", "MalformedURLException", "NumberFormatException", "ParseException"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SwallowedException",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let ignored_exception_types = config
                .str_list_or("ignoredExceptionTypes", EXCEPTIONS_IGNORED_BY_DEFAULT)
                .into_iter()
                .map(|e| {
                    let e = e.strip_prefix('*').unwrap_or(&e);
                    e.strip_suffix('*').unwrap_or(e).to_owned()
                })
                .collect();
            Box::new(SwallowedException {
                meta: meta.clone(),
                ignored_exception_types,
                allowed_exception_name_regex: regex(meta, config, "allowedExceptionNameRegex", "_|(ignore|expected).*"),
            })
        },
    }
}

struct SwallowedException {
    meta: RuleMeta,
    ignored_exception_types: Vec<String>,
    allowed_exception_name_regex: JavaRegex,
}

/// Kotlin `String.contains(other, ignoreCase = true)`.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

impl SwallowedException {
    fn is_exception_unused(&self, ctx: &FileContext<'_>, body: Option<NodeId>, parameter_name: Option<&str>) -> bool {
        let t = ctx.tree;
        let Some(body) = body else { return true };
        !nodes_in(ctx, REFERENCE_EXPRESSION, body).iter().any(|&r| {
            let text = t.node_text(r);
            self.ignored_exception_types.iter().any(|i| i == text) || Some(text) == parameter_name
        })
    }

    /// Whether a throw in the catch body references the exception only through qualified
    /// expressions like `e.message` (directly or via a local variable), losing the exception.
    fn is_exception_swallowed(&self, ctx: &FileContext<'_>, body: Option<NodeId>, parameter_name: Option<&str>) -> bool {
        let t = ctx.tree;
        let Some(body) = body else { return false };
        nodes_in(ctx, THROW, body).iter().any(|&throw| {
            let Some(thrown) = thrown_expression(t, throw) else { return false };
            let mut refs = nodes_in(ctx, REFERENCE_EXPRESSION, thrown)
                .iter()
                .filter_map(|&reference| {
                    let text = t.node_text(reference);
                    if Some(text) == parameter_name {
                        // `getQualifiedExpressionForReceiverOrThis()`
                        Some(
                            t.parent(reference)
                                .filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION))
                                .filter(|p| t.receiver_expression(*p) == Some(reference))
                                .unwrap_or(reference),
                        )
                    } else {
                        find_reference_in_variable(ctx, reference, parameter_name, text, body)
                    }
                })
                .peekable();
            refs.peek().is_some()
                && refs.all(|r| t.kind(r) == DOT_QUALIFIED_EXPRESSION && t.parent(r).is_none_or(|p| t.kind(p) != THROW))
        })
    }
}

/// The initializer of the first local property named `variable_name` in the blocks enclosing
/// `reference` (innermost first, up to the catch body), if it is `<reference_name>` or a
/// qualified expression with receiver `<reference_name>`.
fn find_reference_in_variable(
    ctx: &FileContext<'_>,
    reference: NodeId,
    reference_name: Option<&str>,
    variable_name: &str,
    catch_body: NodeId,
) -> Option<NodeId> {
    let t = ctx.tree;
    let mut block = t.ancestor_of_kind(reference, BLOCK)?;
    loop {
        let property = nodes_in(ctx, PROPERTY, block).iter().copied().find(|p| t.name(*p) == Some(variable_name));
        let found = property.and_then(|p| t.initializer(p)).filter(|&init| {
            if t.kind(init) == DOT_QUALIFIED_EXPRESSION {
                t.receiver_expression(init).map(|r| t.node_text(r)) == reference_name
            } else {
                Some(t.node_text(init)) == reference_name
            }
        });
        if found.is_some() || block == catch_body {
            return found;
        }
        block = t.ancestor_of_kind(block, BLOCK)?;
    }
}

impl Rule for SwallowedException {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &catch in ctx.nodes(CATCH) {
            let Some(param) = catch_parameter(t, catch) else { continue };
            let exception_type = t.type_reference(param).map(|tr| t.node_text(tr));
            let ignored = exception_type.is_some_and(|et| self.ignored_exception_types.iter().any(|i| contains_ignore_case(et, i)));
            if ignored {
                continue;
            }
            let body = catch_body(t, catch);
            let parameter_name = t.name(param);
            let swallowed_or_unused =
                self.is_exception_unused(ctx, body, parameter_name) || self.is_exception_swallowed(ctx, body, parameter_name);
            if swallowed_or_unused && !is_allowed_exception_name(t, catch, &self.allowed_exception_name_regex) {
                ctx.report(param, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/SwallowedExceptionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_a_swallowed_exception() {
        let code = r#"
            fun f() {
                try {
                } catch (e: Exception) {
                    throw IllegalArgumentException()
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_swallowed_exceptions_only_using_exception_strings() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalArgumentException(e.message)
                } catch (f: Exception) {
                    throw Exception(IllegalArgumentException(f.toString()))
                }
            }
        "#;
        assert_eq!(findings(code), 2);
    }

    #[test]
    fn reports_swallowed_exceptions_only_using_exception_strings_via_variables() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    val message = e.message
                    throw IllegalArgumentException(message)
                } catch (f: Exception) {
                    val message = f.toString()
                    throw Exception(IllegalArgumentException(message))
                }
            }
        "#;
        assert_eq!(findings(code), 2);
    }

    #[test]
    fn reports_swallowed_exceptions_only_using_exception_strings_via_variables_in_if_block() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    if (true) {
                        val message = e.message
                        throw IllegalArgumentException(message)
                    }
                } catch (f: Exception) {
                    val message = f.toString()
                    if (true) {
                        throw Exception(IllegalArgumentException(message))
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 2);
    }

    #[test]
    fn reports_swallowed_exceptions_when_it_has_multiple_throw_expressions() {
        let code = r#"
            fun f(condition: Boolean) {
                try {
                    println()
                } catch (e: IllegalStateException) {
                    if (condition) {
                        throw IllegalArgumentException(e.message)
                    }
                    throw IllegalArgumentException(e)
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_swallowed_exceptions_when_it_has_multiple_throw_expressions_2() {
        let code = r#"
            fun f(condition: Boolean) {
                try {
                    println()
                } catch (e: IllegalStateException) {
                    if (condition) {
                        throw IllegalArgumentException(e)
                    }
                    throw IllegalArgumentException(e.message)
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_nested_swallowed_exceptions() {
        let code = r#"
            fun f(condition: Boolean) {
                try {
                    println()
                } catch (e: IllegalStateException) {
                    try {
                    } catch (nested: Exception) {
                        throw IllegalArgumentException()
                    }
                    throw IllegalArgumentException(e)
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_a_swallowed_exception_that_is_not_logged() {
        let code = r#"
            fun f() {
                try {
                } catch (e: Exception) {
                    println()
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    const CATCH_ILLEGAL_ARGUMENT: &str = r#"
        fun f() {
            try {
            } catch (e: IllegalArgumentException) {
            }
        }
    "#;

    const CATCH_EXCEPTION: &str = r#"
        fun f() {
            try {
            } catch (e: Exception) {
            }
        }
    "#;

    #[test]
    fn when_given_list_of_illegal_argument_exception_ignores_given_exception_type_in_configuration() {
        let findings = lint_with(super::provider(), "ignoredExceptionTypes: ['IllegalArgumentException']", &trim_indent(CATCH_ILLEGAL_ARGUMENT));
        assert!(findings.is_empty());
    }

    #[test]
    fn when_given_list_of_illegal_argument_exception_reports_exception_type_that_is_missing_in_the_configuration() {
        let findings = lint_with(super::provider(), "ignoredExceptionTypes: ['IllegalArgumentException']", &trim_indent(CATCH_EXCEPTION));
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn when_given_illegal_argument_exception_ignores_given_exception_type_in_configuration() {
        let findings = lint_with(super::provider(), "ignoredExceptionTypes: 'IllegalArgumentException'", &trim_indent(CATCH_ILLEGAL_ARGUMENT));
        assert!(findings.is_empty());
    }

    #[test]
    fn when_given_illegal_argument_exception_reports_exception_type_that_is_missing_in_the_configuration() {
        let findings = lint_with(super::provider(), "ignoredExceptionTypes: 'IllegalArgumentException'", &trim_indent(CATCH_EXCEPTION));
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn ignores_given_exception_name() {
        let code = trim_indent(
            r#"
                fun f() {
                    try {
                    } catch (myIgnore: IllegalArgumentException) {
                    }
                }
            "#,
        );
        assert!(lint_with(super::provider(), "allowedExceptionNameRegex: 'myIgnore'", &code).is_empty());
    }

    #[test]
    fn reports_exception_name() {
        assert_eq!(lint_with(super::provider(), "allowedExceptionNameRegex: 'myIgnore'", &trim_indent(CATCH_ILLEGAL_ARGUMENT)).len(), 1);
    }

    #[test]
    fn does_not_report_wrapped_exceptions() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalArgumentException(e.message, e)
                } catch (e: Exception) {
                    throw IllegalArgumentException(e)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_used_exception_variables() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalArgumentException) {
                    print(e)
                } catch (e: Exception) {
                    print(e.message)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_an_exception_is_used_as_a_receiver_and_the_return_value_is_thrown() {
        let code = r#"
            fun Exception.transformException(): Exception {
               return this
            }

            fun test() {
               try {
               } catch (e: Exception) {
                  throw e.transformException()
               }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn ignores_exception_name_in_the_catch_clause_by_default() {
        for name in super::EXCEPTIONS_IGNORED_BY_DEFAULT {
            let code = trim_indent(&format!(
                r#"
                import java.net.MalformedURLException
                import java.text.ParseException

                fun f() {{
                    try {{
                    }} catch (e: {name}) {{
                        throw Exception()
                    }}
                }}
                "#
            ));
            assert!(lint(super::provider(), &code).is_empty(), "{name}");
        }
    }

    #[test]
    fn ignores_exception_name_in_the_catch_body_by_default() {
        for name in super::EXCEPTIONS_IGNORED_BY_DEFAULT {
            let instantiation = if *name == "ParseException" { format!("{name}(\"\", 0)") } else { format!("{name}(\"\")") };
            let code = trim_indent(&format!(
                r#"
                import java.net.MalformedURLException
                import java.text.ParseException

                fun f() {{
                    try {{
                    }} catch (e: Exception) {{
                        throw {instantiation}
                    }}
                }}
                "#
            ));
            assert!(lint(super::provider(), &code).is_empty(), "{name}");
        }
    }
}
