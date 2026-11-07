//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyClassBodyRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoEmptyClassBody.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyClassBody",
            rule_set: RULE_SET,
            description: "Reports empty class bodies",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyClassBody { meta: meta.clone() }),
    }
}

struct NoEmptyClassBody {
    meta: RuleMeta,
}

impl Rule for NoEmptyClassBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(CLASS_BODY) {
            if is_empty_block_body(tree, node) && !tree.is_part_of(node, OBJECT_LITERAL) && is_not_companion(tree, node) {
                emit_with_fix(ctx, node, tree.start(node), "Unnecessary block (\"{}\")", || {
                    // Remove the space between declaration and block, and the block itself.
                    let start = match tree.prev_sibling(node) {
                        Some(p) if tree.is_white_space(p) => tree.start(p),
                        _ => tree.start(node),
                    };
                    vec![Edit { start, end: tree.end(node), replacement: String::new() }]
                });
            }
        }
    }
}

fn is_empty_block_body(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.first_child(node).is_some_and(|lbrace| {
        tree.kind(lbrace) == LBRACE
            && tree.kt_next_leaf_matching(lbrace, |l| !tree.is_white_space(l)).is_some_and(|l| tree.kind(l) == RBRACE)
    })
}

/// `parent.firstChildNode.children()` has no child with the text `companion` (the first child of
/// the declaration is its modifier list, if any).
fn is_not_companion(tree: &SyntaxTree, node: NodeId) -> bool {
    let Some(first) = tree.parent(node).and_then(|p| tree.first_child(p)) else { return true };
    !tree.children(first).any(|c| tree.node_text(c) == "companion")
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyClassBodyRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoEmptyClassBody";

    /// Given a class, interface, or object with empty body then do return lint errors
    #[test]
    fn given_a_class_interface_or_object_with_empty_body_then_do_return_lint_errors() {
        let code = r#"class C0{}
class C1 {}
class C1 { }
data class DC0(val v: Any){}
data class DC1(val v: Any) {}
data class DC2(val v: Any) { }
interface I0{}
interface I1 {}
interface I2 { }
object O0{}
object O1 {}
object O2 { }"#;
        let formattedcode = r#"class C0
class C1
class C1
data class DC0(val v: Any)
data class DC1(val v: Any)
data class DC2(val v: Any)
interface I0
interface I1
interface I2
object O0
object O1
object O2"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 9, "Unnecessary block (\"{}\")"),
            (2, 10, "Unnecessary block (\"{}\")"),
            (3, 10, "Unnecessary block (\"{}\")"),
            (4, 27, "Unnecessary block (\"{}\")"),
            (5, 28, "Unnecessary block (\"{}\")"),
            (6, 28, "Unnecessary block (\"{}\")"),
            (7, 13, "Unnecessary block (\"{}\")"),
            (8, 14, "Unnecessary block (\"{}\")"),
            (9, 14, "Unnecessary block (\"{}\")"),
            (10, 10, "Unnecessary block (\"{}\")"),
            (11, 11, "Unnecessary block (\"{}\")"),
            (12, 11, "Unnecessary block (\"{}\")"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class, interface, or object without body then do not return lint errors
    #[test]
    fn given_a_class_interface_or_object_without_body_then_do_not_return_lint_errors() {
        let code = r#"class C1
data class DC1(val v: Any)
interface I1
object O1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class, interface, or object with a non empty body then do not return lint errors
    #[test]
    fn given_a_class_interface_or_object_with_a_non_empty_body_then_do_not_return_lint_errors() {
        let code = r#"class C2 { /**/ }
data class DC2(val v: Any) { /**/ }
interface I2 { /**/ }
object O2 { /**/ }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an object declaration with empty body of an abstract class then do not return lint errors
    #[test]
    fn given_an_object_declaration_with_empty_body_of_an_abstract_class_then_do_not_return_lint_e() {
        let code = r#"abstract class TypeReference<T>
val o = object : TypeReference<HashMap<String, String>>() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function declaration with empty body then do not return lint errors
    #[test]
    fn given_a_function_declaration_with_empty_body_then_do_not_return_lint_errors() {
        let code = r#"fun main() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class declaration with a companion object with empty body then do not return lint errors
    #[test]
    fn given_a_class_declaration_with_a_companion_object_with_empty_body_then_do_not_return_lint() {
        let code = r#"class Foo {
    companion object {}
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

}
