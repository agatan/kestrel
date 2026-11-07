//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ModifierOrderRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper ModifierOrdering.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ModifierOrdering",
            rule_set: RULE_SET,
            description: "Detects modifiers in non default order",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ModifierOrdering { meta: meta.clone() }),
    }
}

/// Subset of `MODIFIER_KEYWORDS_ARRAY` (+ annotation entries) in the expected order.
/// `CONTEXT_RECEIVER_LIST` is an alias of `CONTEXT_PARAMETER_LIST` in the Kotlin PSI.
const ORDERED_MODIFIERS: &[SyntaxKind] = &[
    ANNOTATION_ENTRY,
    CONTEXT_PARAMETER_LIST,
    PUBLIC_KEYWORD,
    PROTECTED_KEYWORD,
    PRIVATE_KEYWORD,
    INTERNAL_KEYWORD,
    EXPECT_KEYWORD,
    ACTUAL_KEYWORD,
    FINAL_KEYWORD,
    OPEN_KEYWORD,
    ABSTRACT_KEYWORD,
    SEALED_KEYWORD,
    CONST_KEYWORD,
    EXTERNAL_KEYWORD,
    OVERRIDE_KEYWORD,
    LATEINIT_KEYWORD,
    TAILREC_KEYWORD,
    VARARG_KEYWORD,
    SUSPEND_KEYWORD,
    INNER_KEYWORD,
    ENUM_KEYWORD,
    ANNOTATION_KEYWORD,
    COMPANION_KEYWORD,
    INLINE_KEYWORD,
    INFIX_KEYWORD,
    OPERATOR_KEYWORD,
    DATA_KEYWORD,
];

fn order_of(kind: SyntaxKind) -> Option<usize> {
    ORDERED_MODIFIERS.iter().position(|k| *k == kind)
}

struct ModifierOrdering {
    meta: RuleMeta,
}

impl Rule for ModifierOrdering {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let mut modifiers: Vec<(usize, ktrs_syntax::NodeId)> = Vec::new();
        for &node in ctx.nodes(MODIFIER_LIST) {
            // `node.getChildren(tokenSet)`
            modifiers.clear();
            modifiers.extend(tree.children(node).filter_map(|c| order_of(tree.kind(c)).map(|o| (o, c))));
            if modifiers.windows(2).all(|w| w[0].0 <= w[1].0) {
                continue;
            }
            // Stable sort, like `sortWith(compareBy { ORDERED_MODIFIERS.indexOf(it.elementType) })`.
            let mut sorted = modifiers.clone();
            sorted.sort_by_key(|m| m.0);
            // `squashAnnotations`: annotations (which may be lengthy or multiline) collapse into a
            // single placeholder.
            let mut parts: Vec<&str> = Vec::with_capacity(sorted.len());
            if sorted.iter().any(|m| tree.kind(m.1) == ANNOTATION_ENTRY) {
                parts.push("@Annotation...");
            }
            parts.extend(sorted.iter().filter(|m| tree.kind(m.1) != ANNOTATION_ENTRY).map(|m| tree.node_text(m.1)));
            let message = format!("Incorrect modifier order (should be \"{}\")", parts.join(" "));
            let originals = &modifiers;
            emit_with_fix(ctx, node, tree.start(node), message, || {
                originals
                    .iter()
                    .zip(sorted.iter())
                    .filter(|(o, s)| o.1 != s.1)
                    .map(|(o, s)| replace(tree, o.1, tree.node_text(s.1)))
                    .collect()
            });
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ModifierOrderRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "ModifierOrdering";

    /// Given class modifiers in incorrect order
    #[test]
    fn given_class_modifiers_in_incorrect_order() {
        let code = r#"abstract @Deprecated open class A { // open is here for test purposes only, otherwise it's redundant
}"#;
        let formattedcode = r#"@Deprecated open abstract class A { // open is here for test purposes only, otherwise it's redundant
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 1, "Incorrect modifier order (should be \"@Annotation... open abstract\")")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 3027 - Given context receiver list in correct order
    #[test]
    fn issue_3027_given_context_receiver_list_in_correct_order() {
        let code = r#"// context receiver
@Bar context(Foo) private fun bar() {}
// context parameter
@Bar context(_: Foo) private fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 3027 - Given context receiver list in incorrect order
    #[test]
    fn issue_3027_given_context_receiver_list_in_incorrect_order() {
        let code = r#"// context receiver
context(Foo) @Bar private fun bar1() {}
private context(Foo) @Bar fun bar2() {}
// context parameter
context(_: Foo) @Bar private fun bar1() {}
private context(_: Foo) @Bar fun bar2() {}"#;
        let formattedcode = r#"// context receiver
@Bar context(Foo) private fun bar1() {}
@Bar context(Foo) private fun bar2() {}
// context parameter
@Bar context(_: Foo) private fun bar1() {}
@Bar context(_: Foo) private fun bar2() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Incorrect modifier order (should be \"@Annotation... context(Foo) private\")"),
            (3, 1, "Incorrect modifier order (should be \"@Annotation... context(Foo) private\")"),
            (5, 1, "Incorrect modifier order (should be \"@Annotation... context(_: Foo) private\")"),
            (6, 1, "Incorrect modifier order (should be \"@Annotation... context(_: Foo) private\")"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given function modifiers in an open abstract class
    #[test]
    fn given_function_modifiers_in_an_open_abstract_class() {
        let code = r#"abstract class A {
    open protected val v = ""
    open suspend internal fun f(v: Any): Any = ""
    lateinit protected var lv: String
}"#;
        let formattedcode = r#"abstract class A {
    protected open val v = ""
    internal open suspend fun f(v: Any): Any = ""
    protected lateinit var lv: String
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 5, "Incorrect modifier order (should be \"protected open\")"),
            (3, 5, "Incorrect modifier order (should be \"internal open suspend\")"),
            (4, 5, "Incorrect modifier order (should be \"protected lateinit\")"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function with a tailrec and protected modifier in incorrect order
    #[test]
    fn given_a_function_with_a_tailrec_and_protected_modifier_in_incorrect_order() {
        let code = r#"class A {
    tailrec protected fun foo(bar: String): String = foo(bar.substringBeforeLast("\n"))
}"#;
        let formattedcode = r#"class A {
    protected tailrec fun foo(bar: String): String = foo(bar.substringBeforeLast("\n"))
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 5, "Incorrect modifier order (should be \"protected tailrec\")")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some overrides with modifiers in incorrect order
    #[test]
    fn given_some_overrides_with_modifiers_in_incorrect_order() {
        let code = r#"class Bar : Foo() {
    override public val v = ""
    suspend override fun f(v: Any): Any = ""
    tailrec override fun foo(bar: String): String = foo(bar.substringBeforeLast(" "))
    override @Annotation fun getSomething() = ""
    suspend @Annotation override public @Woohoo(data = "woohoo") fun doSomething() = ""
}"#;
        let formattedcode = r#"class Bar : Foo() {
    public override val v = ""
    override suspend fun f(v: Any): Any = ""
    override tailrec fun foo(bar: String): String = foo(bar.substringBeforeLast(" "))
    @Annotation override fun getSomething() = ""
    @Annotation @Woohoo(data = "woohoo") public override suspend fun doSomething() = ""
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 5, "Incorrect modifier order (should be \"public override\")"),
            (3, 5, "Incorrect modifier order (should be \"override suspend\")"),
            (4, 5, "Incorrect modifier order (should be \"override tailrec\")"),
            (5, 5, "Incorrect modifier order (should be \"@Annotation... override\")"),
            (6, 5, "Incorrect modifier order (should be \"@Annotation... public override suspend\")"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a suspend function with annotations and modifiers in incorrect order
    #[test]
    fn given_a_suspend_function_with_annotations_and_modifiers_in_incorrect_order() {
        let code = r#"@A
@B(v = [
    "foo",
    "baz",
    "bar"
])
@C
suspend public fun returnsSomething() = """#;
        let formattedcode = r#"@A
@B(v = [
    "foo",
    "baz",
    "bar"
])
@C
public suspend fun returnsSomething() = """#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 1, "Incorrect modifier order (should be \"@Annotation... public suspend\")")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a companion object with a variable having modifiers in incorrect order
    #[test]
    fn given_a_companion_object_with_a_variable_having_modifiers_in_incorrect_order() {
        let code = r#"class Foo {
    companion object {
       const internal val V = ""
    }
}"#;
        let formattedcode = r#"class Foo {
    companion object {
       internal const val V = ""
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 8, "Incorrect modifier order (should be \"internal const\")")]);
        t.assert_formatted(formattedcode);
    }
}
