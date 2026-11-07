//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundAngleBracketsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundAngleBrackets.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, remove, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundAngleBrackets",
            rule_set: RULE_SET,
            description: "Reports spaces around angle brackets",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundAngleBrackets { meta: meta.clone() }),
    }
}

struct SpacingAroundAngleBrackets {
    meta: RuleMeta,
}

/// `trimBeforeLastLine()`: the text from its last newline on (only called on whitespace
/// containing a newline).
fn trim_before_last_line(text: &str) -> &str {
    match text.rfind('\n') {
        Some(i) => &text[i..],
        None => text,
    }
}

fn visit(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    if let Some(opening_bracket) = tree.first_child(node) {
        // Check for rogue spacing before an opening bracket, e.g. Map <String, Int>
        if let Some(before_left_angle) = tree.kt_prev_leaf(opening_bracket).filter(|p| tree.is_white_space(*p)) {
            // Ignore when the whitespace is preceded by certain keywords, e.g. fun <T> func(arg: T) {}
            let allowed = tree
                .kt_prev_leaf(before_left_angle)
                .is_some_and(|l| matches!(tree.kind(l), VAL_KEYWORD | VAR_KEYWORD | FUN_KEYWORD));
            if !allowed {
                emit_with_fix(ctx, node, tree.start(before_left_angle), "Unexpected spacing before \"<\"", || {
                    vec![remove(tree, before_left_angle)]
                });
            }
        }

        // Check for rogue spacing after an opening bracket
        if let Some(after_left_angle) = tree.kt_next_leaf(opening_bracket).filter(|n| tree.is_white_space(*n)) {
            if tree.is_white_space_without_newline(after_left_angle) {
                // e.g. Map< String, Int>
                emit_with_fix(ctx, node, tree.start(after_left_angle), "Unexpected spacing after \"<\"", || {
                    vec![remove(tree, after_left_angle)]
                });
            } else {
                // Spacing with at least one newline is reduced to the last line.
                let text = tree.node_text(after_left_angle);
                let new_line_with_indent = trim_before_last_line(text);
                if new_line_with_indent != text {
                    emit_with_fix(ctx, node, tree.start(after_left_angle), "Single newline expected after \"<\"", || {
                        vec![replace(tree, after_left_angle, new_line_with_indent)]
                    });
                }
            }
        }
    }

    let closing_bracket = tree.last_child(node);
    if let Some(before_right_angle) = closing_bracket.and_then(|c| tree.kt_prev_leaf(c)).filter(|p| tree.is_white_space(*p)) {
        // Check for rogue spacing before a closing bracket
        if tree.is_white_space_without_newline(before_right_angle) {
            // e.g. Map<String, Int >
            emit_with_fix(ctx, node, tree.start(before_right_angle), "Unexpected spacing before \">\"", || {
                vec![remove(tree, before_right_angle)]
            });
        } else {
            let text = tree.node_text(before_right_angle);
            let new_line_with_indent = trim_before_last_line(text);
            if new_line_with_indent != text {
                emit_with_fix(ctx, node, tree.start(before_right_angle), "Single newline expected before \">\"", || {
                    vec![replace(tree, before_right_angle, new_line_with_indent)]
                });
            }
        }
    }
}

impl Rule for SpacingAroundAngleBrackets {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(TYPE_PARAMETER_LIST) {
            visit(ctx, node);
        }
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            visit(ctx, node);
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundAngleBracketsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundAngleBrackets";

    /// Given a type argument list with unnecessary spaces or newlines before or after the angle brackets
    #[test]
    fn given_a_type_argument_list_with_unnecessary_spaces_or_newlines_before_or_after_the_angle_b() {
        let code = r#"val a: Map< Int, String> = mapOf()
val b: Map<Int, String > = mapOf()
val c: Map <Int, String> = mapOf()
val d: Map<
    Int, String
    > = mapOf()
val e: Map<
    Int,
    String
    > = mapOf()
val f: Map
    <
        Int,
        String
    > = mapOf()
val g: Map<Int, List < String > > = mapOf()
val h: Map<
    Int,
    List<
        String
        >
    > = mapOf()"#;
        let formattedcode = r#"val a: Map<Int, String> = mapOf()
val b: Map<Int, String> = mapOf()
val c: Map<Int, String> = mapOf()
val d: Map<
    Int, String
> = mapOf()
val e: Map<
    Int,
    String
> = mapOf()
val f: Map<
    Int,
    String
> = mapOf()
val g: Map<Int, List<String>> = mapOf()
val h: Map<
    Int,
    List<
        String
    >
> = mapOf()"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 12, "Unexpected spacing after \"<\""),
            (2, 23, "Unexpected spacing before \">\""),
            (3, 11, "Unexpected spacing before \"<\""),
            (11, 11, "Unexpected spacing before \"<\""),
            (16, 21, "Unexpected spacing before \"<\""),
            (16, 23, "Unexpected spacing after \"<\""),
            (16, 30, "Unexpected spacing before \">\""),
            (16, 32, "Unexpected spacing before \">\""),
        ]);
        // isFormattedAs not asserted: the expected output depends on the additional IndentationRule
        let _ = formattedcode;
    }

    /// Given type parameter list with unnecessary spaces or newlines before or after the angle brackets
    #[test]
    fn given_type_parameter_list_with_unnecessary_spaces_or_newlines_before_or_after_the_angle_br() {
        let code = r#"public class Foo1<Bar : String> {}
public class Foo2< Bar : String> {}
public class Foo3<Bar : String > {}
public class Foo4 <Bar : String> {}
public class Foo5
    <Bar : String> {}
public class Foo6
    < Bar : String > {}
public class Foo7<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List< String >
        >
    > {}
public class Foo8<

    Bar1 : String,
    Bar2 : String

> {}"#;
        let formattedcode = r#"public class Foo1<Bar : String> {}
public class Foo2<Bar : String> {}
public class Foo3<Bar : String> {}
public class Foo4<Bar : String> {}
public class Foo5<Bar : String> {}
public class Foo6<Bar : String> {}
public class Foo7<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}
public class Foo8<
    Bar1 : String,
    Bar2 : String
> {}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 19, "Unexpected spacing after \"<\""),
            (3, 31, "Unexpected spacing before \">\""),
            (4, 18, "Unexpected spacing before \"<\""),
            (5, 18, "Unexpected spacing before \"<\""),
            (7, 18, "Unexpected spacing before \"<\""),
            (8, 6, "Unexpected spacing after \"<\""),
            (8, 19, "Unexpected spacing before \">\""),
            (13, 14, "Unexpected spacing after \"<\""),
            (13, 21, "Unexpected spacing before \">\""),
            (16, 19, "Single newline expected after \"<\""),
            (19, 18, "Single newline expected before \">\""),
        ]);
        // isFormattedAs not asserted: the expected output depends on the additional IndentationRule
        let _ = formattedcode;
    }

    /// Given a type parameter of an extension function preceded by multiple spaces
    #[test]
    fn given_a_type_parameter_of_an_extension_function_preceded_by_multiple_spaces() {
        let code = r#"public class AngleTest<B : String> {
    val     <T> T.exhaustive get() = this;
    fun     <T> compare(other: T) {}
    var     <T> T.exhaustive: T get() = this;
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given the reified keyword inside angle brackets
    #[test]
    fn given_the_reified_keyword_inside_angle_brackets() {
        let code = r#"interface Consumer< reified T    > {
    fun add(item: T)
}"#;
        let formattedcode = r#"interface Consumer<reified T> {
    fun add(item: T)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 20, "Unexpected spacing after \"<\""),
            (1, 30, "Unexpected spacing before \">\""),
        ]);
        t.assert_formatted(formattedcode);
    }
}
