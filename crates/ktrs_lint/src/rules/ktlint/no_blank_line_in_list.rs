//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLineInListRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoBlankLineInList.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoBlankLineInList",
            rule_set: RULE_SET,
            description: "Disallow blank lines in lists before, between or after any list element.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoBlankLineInList { meta: meta.clone() }),
    }
}

/// `LIST_TYPES` (the MODIFIER_LIST is handled by the separate rule ModifierListSpacingRule).
const LIST_TYPES: &[SyntaxKind] =
    &[SUPER_TYPE_LIST, TYPE_ARGUMENT_LIST, TYPE_CONSTRAINT_LIST, TYPE_PARAMETER_LIST, VALUE_ARGUMENT_LIST, VALUE_PARAMETER_LIST];

struct NoBlankLineInList {
    meta: RuleMeta,
}

/// `treePrev` in O(depth): the node before `id` in preorder is either its parent (no previous sibling) or the
/// last descendant of the previous sibling.
fn prev_sibling(tree: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    let parent = tree.parent(id)?;
    if id.0 == parent.0 + 1 {
        return None;
    }
    let mut c = NodeId(id.0 - 1);
    while tree.parent(c) != Some(parent) {
        c = tree.parent(c)?;
    }
    Some(c)
}

impl Rule for NoBlankLineInList {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHITE_SPACE) {
            // `visitWhiteSpace` only emits when the text has more than two lines; checking this first avoids the
            // sibling lookups for nearly all whitespace.
            if tree.node_text(node).matches('\n').count() < 2 {
                continue;
            }
            if let Some(kind) = tree.parent(node).map(|p| tree.kind(p)).filter(|k| LIST_TYPES.contains(k)) {
                visit_white_space(ctx, node, kind, false);
            }
            // Depending on the list type, the whitespace before the first and after the last element might or might
            // not be part of the list (e.g. the whitespace before the first SUPER_TYPE is a child of the CLASS).
            let next = tree.next_sibling(node);
            if let Some(kind) = next.map(|n| tree.kind(n)).filter(|k| LIST_TYPES.contains(k)) {
                visit_white_space(ctx, node, kind, kind == TYPE_CONSTRAINT_LIST);
            }
            if let Some(kind) = prev_sibling(tree, node).map(|p| tree.kind(p)).filter(|k| LIST_TYPES.contains(k)) {
                let replace_with_single_space = next.is_some_and(|n| tree.kind(n) == CLASS_BODY);
                visit_white_space(ctx, node, kind, replace_with_single_space);
            }
        }
    }
}

fn visit_white_space(ctx: &mut FileContext<'_>, node: NodeId, part_of: SyntaxKind, replace_with_single_space: bool) {
    let tree = ctx.tree;
    let text = tree.node_text(node);
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > 2 {
        // `elementTypeDescription()`: the debug name lower-cased with underscores replaced by spaces.
        let description = part_of.debug_name().to_lowercase().replace('_', " ");
        let first = lines[0];
        let last = lines[lines.len() - 1];
        emit_with_fix(ctx, node, tree.start(node) + 1, format!("Unexpected blank line(s) in {description}"), || {
            if replace_with_single_space {
                vec![replace(tree, node, " ")]
            } else {
                vec![replace(tree, node, format!("{first}\n{last}"))]
            }
        });
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLineInListRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoBlankLineInList";

    /// Given a super type list > Given one or more blank lines before the first super type
    #[test]
    fn given_a_super_type_list_given_one_or_more_blank_lines_before_the_first_super_type() {
        let code = r#"class FooBar:

     
		
    Foo,
    Bar {}"#;
        let formattedcode = r#"class FooBar:
    Foo,
    Bar {}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) in super type list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a super type list > Given one or more blank lines between the super type
    #[test]
    fn given_a_super_type_list_given_one_or_more_blank_lines_between_the_super_type() {
        let code = r#"class FooBar:
    Foo,

     
		
    Bar {}"#;
        let formattedcode = r#"class FooBar:
    Foo,
    Bar {}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in super type list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a super type list > Given one or more blank lines after the last super type
    #[test]
    fn given_a_super_type_list_given_one_or_more_blank_lines_after_the_last_super_type() {
        let code = r#"class FooBar:
    Foo,
    Bar
     
		
    {}"#;
        let formattedcode = r#"class FooBar:
    Foo,
    Bar {}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(4, 1, "Unexpected blank line(s) in super type list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a super type list > Given a class without body and one or more blank lines after the last super type then do not report a violation
    #[test]
    fn given_a_super_type_list_given_a_class_without_body_and_one_or_more_blank_lines_after_the_l() {
        let code = r#"class FooBar:
    Foo,
    Bar

     
		"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given a type constraint list > Given one or more blank lines before the first type constraint
    #[test]
    fn given_a_type_constraint_list_given_one_or_more_blank_lines_before_the_first_type_constrain() {
        let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where
     
		
          A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let formattedcode = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(6, 1, "Unexpected blank line(s) in type constraint list")]);
        // The formatted code relies on the additional IndentationRule; not asserted here.
        let _ = formattedcode;
    }

    /// Given a type constraint list > Given one or more blank lines between the super type
    #[test]
    fn given_a_type_constraint_list_given_one_or_more_blank_lines_between_the_super_type() {
        let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
     
		
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let formattedcode = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(6, 1, "Unexpected blank line(s) in type constraint list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type constraint list > Given one or more blank lines after the last super type
    #[test]
    fn given_a_type_constraint_list_given_one_or_more_blank_lines_after_the_last_super_type() {
        let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider
     
		
    {
}"#;
        let formattedcode = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(7, 1, "Unexpected blank line(s) in type constraint list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type constraint list > Given a class without body and one or more blank lines after the last super type then do not report a violation
    #[test]
    fn given_a_type_constraint_list_given_a_class_without_body_and_one_or_more_blank_lines_after() {
        let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider
     
		"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given a type argument list > Given one or more blank lines before the first type argument
    #[test]
    fn given_a_type_argument_list_given_one_or_more_blank_lines_before_the_first_type_argument() {
        let code = r#"val foobar: FooBar<

     
		
    Foo,
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let formattedcode = r#"val foobar: FooBar<
    Foo,
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) in type argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type argument list > Given one or more blank lines between type arguments
    #[test]
    fn given_a_type_argument_list_given_one_or_more_blank_lines_between_type_arguments() {
        let code = r#"val foobar: FooBar<
    Foo,

     
		
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let formattedcode = r#"val foobar: FooBar<
    Foo,
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in type argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type argument list > Given one or more blank lines after the last type argument
    #[test]
    fn given_a_type_argument_list_given_one_or_more_blank_lines_after_the_last_type_argument() {
        let code = r#"val foobar: FooBar<
    Foo,

     
		
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let formattedcode = r#"val foobar: FooBar<
    Foo,
    Bar,
    > = FooBar(Foo(), Bar())"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in type argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type parameter value list > Given one or more blank lines before the first type parameter
    #[test]
    fn given_a_type_parameter_value_list_given_one_or_more_blank_lines_before_the_first_type_para() {
        let code = r#"fun <

     
		
    Foo,
    Bar,
    > foobar()"#;
        let formattedcode = r#"fun <
    Foo,
    Bar,
    > foobar()"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) in type parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type parameter value list > Given one or more blank lines between type parameters
    #[test]
    fn given_a_type_parameter_value_list_given_one_or_more_blank_lines_between_type_parameters() {
        let code = r#"fun <
    Foo,

     
		
    Bar,
    > foobar()"#;
        let formattedcode = r#"fun <
    Foo,
    Bar,
    > foobar()"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in type parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type parameter value list > Given one or more blank lines after the last type parameter
    #[test]
    fn given_a_type_parameter_value_list_given_one_or_more_blank_lines_after_the_last_type_parame() {
        let code = r#"fun <
    Foo,
    Bar,

     
		
    > foobar()"#;
        let formattedcode = r#"fun <
    Foo,
    Bar,
    > foobar()"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(4, 1, "Unexpected blank line(s) in type parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value argument list > Given a function call containing one or more blank lines before the first argument
    #[test]
    fn given_a_value_argument_list_given_a_function_call_containing_one_or_more_blank_lines_befor() {
        let code = r#"val foobar = foobar(

     
		
    "foo",
    "bar",
)"#;
        let formattedcode = r#"val foobar = foobar(
    "foo",
    "bar",
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) in value argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value argument list > Given a function call containing one or more blank lines between the arguments
    #[test]
    fn given_a_value_argument_list_given_a_function_call_containing_one_or_more_blank_lines_betwe() {
        let code = r#"val foobar = foobar(
    "foo",

     
		
    "bar",
)"#;
        let formattedcode = r#"val foobar = foobar(
    "foo",
    "bar",
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in value argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value argument list > Given a function call containing one or more blank lines after the last argument
    #[test]
    fn given_a_value_argument_list_given_a_function_call_containing_one_or_more_blank_lines_after() {
        let code = r#"val foobar = foobar(
    "foo",
    "bar",

     
		
)"#;
        let formattedcode = r#"val foobar = foobar(
    "foo",
    "bar",
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(4, 1, "Unexpected blank line(s) in value argument list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value parameter list > Given a function signature containing one or more blank lines before the first parameter
    #[test]
    fn given_a_value_parameter_list_given_a_function_signature_containing_one_or_more_blank_lines() {
        let code = r#"fun foobar(

     
		
    foo: String,
    bar: String,
)"#;
        let formattedcode = r#"fun foobar(
    foo: String,
    bar: String,
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) in value parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value parameter list > Given a function signature containing one or more blank lines between the parameters
    #[test]
    fn given_a_value_parameter_list_given_a_function_signature_containing_one_or_more_blank_lines_2() {
        let code = r#"fun foobar(
    foo: String,

     
		
    bar: String,
)"#;
        let formattedcode = r#"fun foobar(
    foo: String,
    bar: String,
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Unexpected blank line(s) in value parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a value parameter list > Given a function signature containing one or more blank lines after the last parameter
    #[test]
    fn given_a_value_parameter_list_given_a_function_signature_containing_one_or_more_blank_lines_3() {
        let code = r#"fun foobar(
    foo: String,
    bar: String,

     
		

)"#;
        let formattedcode = r#"fun foobar(
    foo: String,
    bar: String,
)"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(4, 1, "Unexpected blank line(s) in value parameter list")]);
        t.assert_formatted(formattedcode);
    }
}
