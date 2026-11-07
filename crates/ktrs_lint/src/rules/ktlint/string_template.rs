//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StringTemplateRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper StringTemplate.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringTemplate",
            rule_set: RULE_SET,
            description: "Detects simplifications in template strings",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(StringTemplate { meta: meta.clone() }),
    }
}

struct StringTemplate {
    meta: RuleMeta,
}

impl Rule for StringTemplate {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(LONG_STRING_TEMPLATE_ENTRY) {
            remove_redundant_to_string(ctx, node);
            check_for_redundant_curly_braces(ctx, node);
        }
    }
}

fn remove_redundant_to_string(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(dot_qualified_expression) = tree.find_child(node, DOT_QUALIFIED_EXPRESSION) else {
        return;
    };
    // `splitCodeChildren()` requires exactly three code children (ktlint throws otherwise, which
    // only happens for malformed code).
    let mut code_children = tree.children(dot_qualified_expression).filter(|c| tree.is_code(*c));
    let (Some(receiver), Some(dot), Some(selector), None) =
        (code_children.next(), code_children.next(), code_children.next(), code_children.next())
    else {
        return;
    };
    if tree.kind(receiver) != SUPER_EXPRESSION && tree.kind(selector) == CALL_EXPRESSION && tree.node_text(selector) == "toString()" {
        emit_with_fix(ctx, node, tree.start(dot), "Redundant \".toString()\" call in string template", || {
            // Replace the dot qualified expression by its receiver, then remove the curly braces
            // if they became redundant.
            let entry = tree.node_text(node);
            let n = tree.node(node);
            let d = tree.node(dot_qualified_expression);
            let new_text = format!(
                "{}{}{}",
                &entry[..(d.start - n.start) as usize],
                tree.node_text(receiver),
                &entry[(d.end - n.start) as usize..]
            );
            let replacement = without_redundant_curly_braces(&new_text).unwrap_or(new_text);
            vec![replace(tree, node, replacement)]
        });
    }
}

fn check_for_redundant_curly_braces(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let text = tree.node_text(node);
    if !is_string_template(text) {
        return;
    }
    let first = tree.children(node).find(|c| tree.kind(*c) != LONG_TEMPLATE_ENTRY_START);
    if !first.is_some_and(|f| matches!(tree.kind(f), REFERENCE_EXPRESSION | THIS_EXPRESSION)) {
        return;
    }
    let redundant = tree.next_sibling(node).is_some_and(|next| {
        tree.kind(next) == CLOSING_QUOTE
            || (tree.kind(next) == LITERAL_STRING_TEMPLATE_ENTRY && !starts_with_identifier_char(tree.node_text(next)))
    });
    if !redundant {
        return;
    }
    // `prevSibling20!!.startOffset + 2` (UTF-16 offset arithmetic); the entry always follows the
    // opening quote or another entry.
    let Some(prev) = tree.prev_sibling(node) else {
        return;
    };
    let offset = advance_utf16(tree, tree.start(prev), 2);
    emit_with_fix(ctx, node, offset, "Redundant curly braces", || {
        without_redundant_curly_braces(text).map(|t| vec![replace(tree, node, t)]).unwrap_or_default()
    });
}

/// `removeCurlyBracesIfRedundant` on the entry text: `${foo}` -> `$foo`.
fn without_redundant_curly_braces(text: &str) -> Option<String> {
    is_string_template(text).then(|| format!("${}", &text[2..text.len() - 1]))
}

/// `isStringTemplate`: `${identifier}`.
fn is_string_template(text: &str) -> bool {
    // `text.substring(2, text.length - 1)` would throw for texts shorter than 3 characters.
    text.starts_with("${") && text.len() >= 3 && text.is_char_boundary(text.len() - 1) && is_part_of_identifier(&text[2..text.len() - 1])
}

/// `String.isPartOfIdentifier()` (`Char.isLetterOrDigit`).
fn is_part_of_identifier(s: &str) -> bool {
    s == "_" || s.chars().all(char::is_alphanumeric)
}

/// `text.substring(0, 1).isPartOfIdentifier()`: only the first UTF-16 code unit is checked, so a
/// supplementary character (a lone high surrogate) never counts.
fn starts_with_identifier_char(text: &str) -> bool {
    match text.chars().next() {
        Some(c) if c.len_utf16() == 1 => c == '_' || c.is_alphanumeric(),
        _ => false,
    }
}

/// Byte offset `units` UTF-16 code units after byte offset `start`.
fn advance_utf16(tree: &SyntaxTree, start: u32, units: usize) -> u32 {
    let mut offset = start as usize;
    let mut left = units;
    for c in tree.text()[offset..].chars() {
        if left == 0 {
            break;
        }
        left = left.saturating_sub(c.len_utf16());
        offset += c.len_utf8();
    }
    offset as u32
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StringTemplateRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "StringTemplate";

    /// Given some redundant toString calls
    #[test]
    fn given_some_redundant_tostring_calls() {
        let code = r#"val foo1 = "${String::class.toString()}"
val foo2 = """${Int::class.toString()}"""

class Foo() {
    override fun toString(): String = "Override hashcode = ${super.hashCode().toString()}"
}"#;
        let formattedcode = r#"val foo1 = "${String::class}"
val foo2 = """${Int::class}"""

class Foo() {
    override fun toString(): String = "Override hashcode = ${super.hashCode()}"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 28, "Redundant \".toString()\" call in string template"),
            (2, 27, "Redundant \".toString()\" call in string template"),
            (5, 78, "Redundant \".toString()\" call in string template"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a redundant toString call for which also the curly braces become redundant after removal of toString
    #[test]
    fn given_a_redundant_tostring_call_for_which_also_the_curly_braces_become_redundant_after_rem() {
        let code = r#"val foo = "${foo.toString()}""#;
        let formattedcode = r#"val foo = "$foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 17, "Redundant \".toString()\" call in string template")]);
        t.assert_formatted(formattedcode);
    }

    /// Given 'super' as receiver, followed by a toString call then do not remove the toString call
    #[test]
    fn given_super_as_receiver_followed_by_a_tostring_call_then_do_not_remove_the_tostring_call() {
        let code = r#"val foo = "${super.toString()}""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some redundant curly braces
    #[test]
    fn given_some_redundant_curly_braces() {
        let code = r#"val foo1 = "${foo}.hello"
val foo2 = "${foo}""#;
        let formattedcode = r#"val foo1 = "$foo.hello"
val foo2 = "$foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 14, "Redundant curly braces"),
            (2, 14, "Redundant curly braces"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some string template not wrapped in curly braces
    #[test]
    fn given_some_string_template_not_wrapped_in_curly_braces() {
        let code = r#"val foo1 = "$bar"
val foo2 = """$bar"""
val foo3 = "$bar.length""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some string templates wrapped in curly braces which are not redundant
    #[test]
    fn given_some_string_templates_wrapped_in_curly_braces_which_are_not_redundant() {
        let code = r#"val foo1 = "${bar}length"
val foo2 = "${bar.length}.hello"
val foo3 = "bar.length is ${bar.length}"
val foo4 = "$9.99"
val foo5 = "Found: ${if (bar > 0) "yes" else "no"}""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given the Suppress annotation on RemoveCurlyBracesFromTemplate > Given a function declaration annotated with Suppress RemoveCurlyBracesFromTemplate
    /// Deviation: ktlint maps `@Suppress("RemoveCurlyBracesFromTemplate")` to this rule; detekt
    /// does not apply ktlint suppressions, so all three templates are reported.
    #[test]
    fn given_the_suppress_annotation_on_removecurlybracesfromtemplate_given_a_function_declaratio() {
        let code = r#"fun foo1() = "Foo = ${foo}"

@Suppress("RemoveCurlyBracesFromTemplate")
fun foo2() = "Foo = ${foo}"

@Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
fun foo3() = "Foo = ${foo}""#;
        let formattedcode = r#"fun foo1() = "Foo = $foo"

@Suppress("RemoveCurlyBracesFromTemplate")
fun foo2() = "Foo = $foo"

@Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
fun foo3() = "Foo = $foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 17, "Redundant curly braces"), (4, 17, "Redundant curly braces"), (7, 17, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given the Suppress annotation on RemoveCurlyBracesFromTemplate > Given a variable declaration annotated with Suppress RemoveCurlyBracesFromTemplate
    /// Deviation: ktlint maps `@Suppress("RemoveCurlyBracesFromTemplate")` to this rule; detekt
    /// does not apply ktlint suppressions, so all three templates are reported.
    #[test]
    fn given_the_suppress_annotation_on_removecurlybracesfromtemplate_given_a_variable_declaratio() {
        let code = r#"val foo1 = "Foo = ${foo}"

@Suppress("RemoveCurlyBracesFromTemplate")
val foo2 = "Foo = ${foo}"

@Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
val foo3 = "Foo = ${foo}""#;
        let formattedcode = r#"val foo1 = "Foo = $foo"

@Suppress("RemoveCurlyBracesFromTemplate")
val foo2 = "Foo = $foo"

@Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
val foo3 = "Foo = $foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 15, "Redundant curly braces"), (4, 15, "Redundant curly braces"), (7, 15, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given the Suppress annotation on RemoveCurlyBracesFromTemplate > Given a statement annotated with Suppress RemoveCurlyBracesFromTemplate
    /// Deviation: ktlint maps `@Suppress("RemoveCurlyBracesFromTemplate")` to this rule; detekt
    /// does not apply ktlint suppressions, so all three templates are reported.
    #[test]
    fn given_the_suppress_annotation_on_removecurlybracesfromtemplate_given_a_statement_annotated() {
        let code = r#"fun foo() {
    println("Foo = ${foo}")
    @Suppress("RemoveCurlyBracesFromTemplate")
    println("Foo = ${foo}")
    @Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
    println("Foo = ${foo}")
}"#;
        let formattedcode = r#"fun foo() {
    println("Foo = $foo")
    @Suppress("RemoveCurlyBracesFromTemplate")
    println("Foo = $foo")
    @Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
    println("Foo = $foo")
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 16, "Redundant curly braces"), (4, 16, "Redundant curly braces"), (6, 16, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given the Suppress annotation on RemoveCurlyBracesFromTemplate > Given a getter annotated with Suppress RemoveCurlyBracesFromTemplate
    /// Deviation: ktlint maps `@Suppress("RemoveCurlyBracesFromTemplate")` to this rule; detekt
    /// does not apply ktlint suppressions, so all three templates are reported.
    #[test]
    fn given_the_suppress_annotation_on_removecurlybracesfromtemplate_given_a_getter_annotated_wi() {
        let code = r#"class Foo {
    val foo1
        get() = "Foo = ${foo}"

    @Suppress("RemoveCurlyBracesFromTemplate")
    val foo2
        get() = "Foo = ${foo}"

    @Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
    val foo3
        get() = "Foo = ${foo}"
}"#;
        let formattedcode = r#"class Foo {
    val foo1
        get() = "Foo = $foo"

    @Suppress("RemoveCurlyBracesFromTemplate")
    val foo2
        get() = "Foo = $foo"

    @Suppress("RemoveCurlyBracesFromTemplate", "OtherSuppression")
    val foo3
        get() = "Foo = $foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 20, "Redundant curly braces"), (7, 20, "Redundant curly braces"), (11, 20, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given the Suppress annotation on RemoveCurlyBracesFromTemplate > Given a class annotated with Suppress RemoveCurlyBracesFromTemplate
    /// Deviation: ktlint maps `@Suppress("RemoveCurlyBracesFromTemplate")` to this rule; detekt
    /// does not apply ktlint suppressions, so all three templates are reported.
    #[test]
    fn given_the_suppress_annotation_on_removecurlybracesfromtemplate_given_a_class_annotated_wit() {
        let code = r#"class Foo1 {
    val foo
        get() = "Foo = ${foo}"
}
@Suppress("RemoveCurlyBracesFromTemplate")
class Foo2 {
    val foo
        get() = "Foo = ${foo}"
}
@Suppress("RemoveCurlyBracesFromTemplate")
class Foo3 {
    val foo
        get() = "Foo = ${foo}"
}"#;
        let formattedcode = r#"class Foo1 {
    val foo
        get() = "Foo = $foo"
}
@Suppress("RemoveCurlyBracesFromTemplate")
class Foo2 {
    val foo
        get() = "Foo = $foo"
}
@Suppress("RemoveCurlyBracesFromTemplate")
class Foo3 {
    val foo
        get() = "Foo = $foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 20, "Redundant curly braces"), (8, 20, "Redundant curly braces"), (13, 20, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given 'this' keyword in string-template wrapped in curly braces
    #[test]
    fn given_this_keyword_in_string_template_wrapped_in_curly_braces() {
        let code = r#"class Foo {
    fun foo() {
        println("${this}")
        println("${this@F}")
    }
}"#;
        let formattedcode = r#"class Foo {
    fun foo() {
        println("$this")
        println("${this@F}")
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 19, "Redundant curly braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some keywords in string-template wrapped in curly braces
    #[test]
    fn given_some_keywords_in_string_template_wrapped_in_curly_braces() {
        let code = r#"class F {
    fun keyword() {
        println("${null}")
        println("${true}")
        println("${false}")
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 996, 1044 - Given a string-template with a redundant toString call should not lead to a failure in the UnusedImportsRule
    #[test]
    fn issue_996_1044_given_a_string_template_with_a_redundant_tostring_call_should_not_lead_to_a() {
        let code = r#"fun foo() = 1
fun test() {
    println("${foo().toString()}")
}"#;
        let formattedcode = r#"fun foo() = 1
fun test() {
    println("${foo()}")
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 21, "Redundant \".toString()\" call in string template")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a string template immediately followed by non-whitespace character
    #[test]
    fn given_a_string_template_immediately_followed_by_non_whitespace_character() {
        let code = r#"fun test(foo: String, bar: String) {
    println("${foo}text:$bar")
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2615 - Given a string template with redundant curly braces then do not remove the corresponding import
    #[test]
    fn issue_2615_given_a_string_template_with_redundant_curly_braces_then_do_not_remove_the_corr() {
        let code = r#"import java.io.File.separator

val s = "${separator} is a file separator""#;
        let formattedcode = r#"import java.io.File.separator

val s = "$separator is a file separator""#;
        // The NoUnusedImportsRule assertion is for the additional rule only.
        lint(ID, code).assert_formatted(formattedcode);
    }
}
