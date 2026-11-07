//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoLineBreakBeforeAssignmentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoLineBreakBeforeAssignment.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoLineBreakBeforeAssignment",
            rule_set: RULE_SET,
            description: "Reports line breaks before assignment",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoLineBreakBeforeAssignment { meta: meta.clone() }),
    }
}

struct NoLineBreakBeforeAssignment {
    meta: RuleMeta,
}

impl Rule for NoLineBreakBeforeAssignment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &eq in ctx.nodes(EQ) {
            // Collect the run of non-code siblings directly before `=` (closest first) in one
            // forward pass over the parent's children; its first element is `prevSibling20`.
            let Some(parent) = tree.parent(eq) else { continue };
            let mut run: Vec<NodeId> = Vec::new();
            for c in tree.children(parent) {
                if c == eq {
                    break;
                }
                if tree.is_code(c) {
                    run.clear();
                } else {
                    run.push(c);
                }
            }
            let Some(&ws) = run.last() else { continue };
            if !tree.is_white_space_with_newline(ws) {
                continue;
            }
            emit_with_fix(ctx, eq, tree.start(ws), "Line break before assignment is not allowed", || fix(tree, eq, run[0]));
        }
    }
}

/// Moves `=` before the first non-code sibling (`before`) of the run preceding it, surrounded by
/// spaces, and removes the old `=` together with the whitespace following it.
fn fix(tree: &SyntaxTree, eq: NodeId, before: NodeId) -> Vec<Edit> {
    let mut inserted = String::new();
    // `before.prevSibling20.isWhiteSpace20`: `before` starts the non-code run, so its previous
    // sibling is code (or absent).
    inserted.push(' ');
    inserted.push('=');
    if !tree.is_white_space(before) {
        inserted.push(' ');
    }
    let end = match tree.next_sibling(eq) {
        Some(n) if tree.is_white_space(n) => tree.end(n),
        _ => tree.end(eq),
    };
    vec![insert_at(tree.start(before), inserted), Edit { start: tree.start(eq), end, replacement: String::new() }]
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoLineBreakBeforeAssignmentRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoLineBreakBeforeAssignment";

    /// Given a single line declaration then do not return a lint error
    #[test]
    fn given_a_single_line_declaration_then_do_not_return_a_lint_error() {
        let code = r#"val valA = """#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a declaration with a linebreak between the equals sign and the value then do not return a lint error
    #[test]
    fn given_a_declaration_with_a_linebreak_between_the_equals_sign_and_the_value_then_do_not_ret() {
        let code = r#"val valA =
      """#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a variable declaration with a newline before the equals sign
    #[test]
    fn given_a_variable_declaration_with_a_newline_before_the_equals_sign() {
        let code = r#"val valA
      = """#;
        let formattedcode = r#"val valA =
      """#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 9, "Line break before assignment is not allowed")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function declaration with a newline before the equals sign
    #[test]
    fn given_a_function_declaration_with_a_newline_before_the_equals_sign() {
        let code = r#"fun funA()
      = """#;
        let formattedcode = r#"fun funA() =
      """#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Line break before assignment is not allowed")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 693 - Given a function declaration without space after the equals sign
    #[test]
    fn issue_693_given_a_function_declaration_without_space_after_the_equals_sign() {
        let code = r#"fun a()
        =f()"#;
        let formattedcode = r#"fun a() =
        f()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 8, "Line break before assignment is not allowed")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an EOL comment > Given an EOL comment on a separate line between the function return type and the equals sign then do return a lint error
    #[test]
    fn given_an_eol_comment_given_an_eol_comment_on_a_separate_line_between_the_function_return_t() {
        let code = r#"fun sum(a: Int, b: Int): Int
    // comment
    = a + b"#;
        let formattedcode = r#"fun sum(a: Int, b: Int): Int =
    // comment
    a + b"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "Line break before assignment is not allowed")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an EOL comment > Given an EOL comment on same line as the function return type and the equals sign on the next line then do return a lint error
    #[test]
    fn given_an_eol_comment_given_an_eol_comment_on_same_line_as_the_function_return_type_and_the() {
        let code = r#"fun sum1(a: Int, b: Int): Int // comment
    = a + b
fun sum2(a: Int, b: Int): Int// comment
    = a + b"#;
        let formattedcode = r#"fun sum1(a: Int, b: Int): Int = // comment
    a + b
fun sum2(a: Int, b: Int): Int = // comment
    a + b"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 41, "Line break before assignment is not allowed"),
            (3, 40, "Line break before assignment is not allowed"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1039 - Given a function declaration with a parameter having a linebreak before the equals sign of the default value then do return a lint error
    #[test]
    fn issue_1039_given_a_function_declaration_with_a_parameter_having_a_linebreak_before_the_equ() {
        let code = r#"fun test(b: Boolean?
= null): Int = 3"#;
        let formattedcode = r#"fun test(b: Boolean? =
null): Int = 3"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 21, "Line break before assignment is not allowed")]);
        t.assert_formatted(formattedcode);
    }
}
