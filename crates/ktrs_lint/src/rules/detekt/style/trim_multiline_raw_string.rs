//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/TrimMultilineRawString.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TrimMultilineRawString",
            rule_set: "style",
            description: "Multiline raw strings should be followed by `trimMargin()` or `trimIndent()`.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(TrimMultilineRawString {
                meta: meta.clone(),
                trimming_methods: config.str_list_or("trimmingMethods", &["trimIndent", "trimMargin"]),
            })
        },
    }
}

struct TrimMultilineRawString {
    meta: RuleMeta,
    trimming_methods: Vec<String>,
}

/// `isRawStringWithLineBreak()`.
fn is_raw_string_with_line_break(t: &SyntaxTree, s: NodeId) -> bool {
    let text = t.node_text(s);
    text.starts_with("\"\"\"")
        && text.ends_with("\"\"\"")
        && t.children_of_kind(s, LITERAL_STRING_TEMPLATE_ENTRY).any(|e| t.node_text(e).contains('\n'))
}

/// `isTrimmed(trimmingMethods)`: `"""...""".method()` with the string as direct receiver.
fn is_trimmed(t: &SyntaxTree, s: NodeId, methods: &[String]) -> bool {
    let Some(q) = t.parent(s).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) else { return false };
    if t.receiver_expression(q) != Some(s) {
        return false;
    }
    let callee = t.selector_expression(q).filter(|c| t.kind(*c) == CALL_EXPRESSION).and_then(|c| t.callee_expression(c));
    callee.is_some_and(|c| methods.iter().any(|m| m == t.node_text(c)))
}

/// `isExpectedAsConstant()`: const initializer, annotation argument or annotation constructor default.
fn is_expected_as_constant(t: &SyntaxTree, s: NodeId) -> bool {
    if let Some(p) = t.ancestor_of_kind(s, PROPERTY) {
        if t.initializer(p) == Some(s) && t.has_modifier(p, CONST_KEYWORD) {
            return true;
        }
    }
    if let Some(arg) = t.ancestor_of_kind(s, VALUE_ARGUMENT) {
        if t.argument_expression(arg) == Some(s) && t.parent(arg).and_then(|l| t.parent(l)).is_some_and(|e| t.kind(e) == ANNOTATION_ENTRY) {
            return true;
        }
    }
    if let Some(param) = t.ancestor_of_kind(s, VALUE_PARAMETER) {
        if t.default_value(param) == Some(s) {
            let ctor = t.parent(param).and_then(|l| t.parent(l)).filter(|c| t.kind(*c) == PRIMARY_CONSTRUCTOR);
            if ctor.and_then(|c| t.parent(c)).is_some_and(|class| t.kind(class) == CLASS && t.is_annotation_class(class)) {
                return true;
            }
        }
    }
    false
}

impl Rule for TrimMultilineRawString {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &s in ctx.nodes(STRING_TEMPLATE) {
            if is_raw_string_with_line_break(t, s) && !is_trimmed(t, s, &self.trimming_methods) && !is_expected_as_constant(t, s) {
                ctx.report(s, "Multiline raw strings should be followed by `trimMargin()` or `trimIndent()`");
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/TrimMultilineRawStringSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;

    count_case!(raises_multiline_raw_strings_without_trim, "", r#"
        val a = """
        Hello world!
        """
    "#, 1);
    count_case!(doesnt_raise_multiline_raw_strings_with_custom_default_configured_trim_indent_method, "", r#"
        val a = """
        Hello world!
        """.trimIndent()
    "#, 0);
    count_case!(doesnt_raise_multiline_raw_strings_with_custom_configured_custom_trim_method, "trimmingMethods: ['customTrim']", r#"
        fun String.customTrim() = this
        val a = """
        Hello world!
        """.customTrim()
    "#, 0);
    count_case!(raises_multiline_raw_strings_with_length, "", r#"
        val a = """
        Hello world!
        """.length
    "#, 1);
    count_case!(doesnt_raise_multiline_raw_strings_with_trim_indent, "", r#"
        val a = """
        Hello world!
        """.trimIndent()
    "#, 0);
    count_case!(doesnt_raise_multiline_raw_strings_with_trim_margin, "", r#"
        val a = """
        |Hello world!
        """.trimMargin()
    "#, 0);
    count_case!(doesnt_raise_multiline_raw_strings_with_trim_margin_with_parameter, "", r#"
        val a = """
        >Hello world!
        """.trimMargin(">")
    "#, 0);
    count_case!(dont_raise_one_line_raw_strings, "", r#"val a = """Hello world!""""#, 0);
    count_case!(doesnt_raise_if_it_is_not_a_raw_string, "", r#"val a = "Hello world!""#, 0);
    count_case!(doesnt_raise_if_it_is_not_a_raw_string_multiline, "", r#"
        val a = "Hello ${
            "cruel"
        } world!"
    "#, 0);
    count_case!(doesnt_raise_on_constant, "", r#"
        object O {
            const val s =
                """
                    Given something
                    When something
                    Then something
                """
        }
    "#, 0);
    count_case!(doesnt_raise_on_annotation_entry_arguments, "", r#"
        annotation class DisplayName(val s: String)
        @DisplayName(
            """
                Given something
                When something
                Then something
            """
        )
        class Foo
    "#, 0);
    count_case!(doesnt_raise_on_annotation_constructor_parameters, "", r#"
        annotation class DisplayName(
            val s: String =
                """
                    Given something
                    When something
                    Then something
                """
        )
    "#, 0);
    count_case!(raises_on_function_arguments, "", r#"
        fun foo(s: String) {}
        val bar = foo(
            """
                Given something
                When something
                Then something
            """
        )
        class Foo
    "#, 1);
    count_case!(raises_on_class_constructor_parameters, "", r#"
        class Foo(
            val s: String =
                """
                    Given something
                    When something
                    Then something
                """
        )
    "#, 1);
}
