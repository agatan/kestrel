//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ModifierOrder.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::{self, *};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

/// Subset of `KtTokens.MODIFIER_KEYWORDS_ARRAY` in the expected order.
const ORDER: &[SyntaxKind] = &[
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
    FUN_KEYWORD,
    COMPANION_KEYWORD,
    INLINE_KEYWORD,
    VALUE_KEYWORD,
    INFIX_KEYWORD,
    OPERATOR_KEYWORD,
    DATA_KEYWORD,
];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ModifierOrder",
            rule_set: "style",
            description: "Modifiers are not in the correct order. Consider to reorder these modifiers.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ModifierOrder { meta: meta.clone() }),
    }
}

struct ModifierOrder {
    meta: RuleMeta,
}

/// `order.indexOf(it)`: -1 for modifiers outside of [ORDER].
fn order_index(kind: SyntaxKind) -> i32 {
    ORDER.iter().position(|k| *k == kind).map_or(-1, |i| i as i32)
}

impl Rule for ModifierOrder {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &list in ctx.nodes(MODIFIER_LIST) {
            let modifiers: Vec<_> = t.children(list).filter(|c| t.kind(*c).is_modifier_keyword()).collect();
            if modifiers.len() < 2 {
                continue;
            }
            let mut sorted = modifiers.clone();
            // Stable sort, like Kotlin's `sortedWith`.
            sorted.sort_by_key(|m| order_index(t.kind(*m)));
            if sorted.iter().zip(&modifiers).any(|(a, b)| t.kind(*a) != t.kind(*b)) {
                let modifier_string = sorted.iter().map(|m| t.node_text(*m)).collect::<Vec<_>>().join(" ");
                ctx.report(list, format!("Modifier order should be: {modifier_string}"));
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ModifierOrderSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn kt_classes_should_report_incorrectly_ordered_modifiers() {
        let check = |code: &str, msg: &str| assert_eq!(messages(&lint(super::provider(), code)), vec![msg]);
        check("data internal class Test(val test: String)", "Modifier order should be: internal data");
        check("actual private class Test(val test: String)", "Modifier order should be: private actual");
        check("annotation expect class Test", "Modifier order should be: expect annotation");
    }

    #[test]
    fn kt_classes_does_not_report_correctly_ordered_modifiers() {
        assert_eq!(count("internal data class Test(val test: String)"), 0);
        assert_eq!(count("private actual class Test(val test: String)"), 0);
        assert_eq!(count("expect annotation class Test"), 0);
        assert_eq!(count("private /* comment */ data class Test(val test: String)"), 0);
    }

    #[test]
    fn parameter_should_report_wrongly_ordered_modifiers() {
        assert_eq!(count("lateinit internal var test: String"), 1);
    }

    #[test]
    fn parameter_should_not_report_correctly_ordered_modifiers() {
        assert_eq!(count("internal lateinit var test: String"), 0);
    }

    #[test]
    fn overridden_function_should_report_incorrectly_ordered_modifiers() {
        let code = r#"
            abstract class A {
                abstract fun test()
            }
            abstract class Test : A() {
                override open fun test() {}
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn overridden_function_should_not_report_correctly_ordered_modifiers() {
        let code = r#"
            abstract class A {
                abstract fun test()
            }
            abstract class Test : A() {
                override fun test() {}
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn tailrec_function_should_report_incorrectly_ordered_modifiers() {
        let code = r#"
            public class A {
                tailrec private fun foo(x: Double = 1.0): Double = 1.0
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn tailrec_function_should_not_report_correctly_ordered_modifiers() {
        let code = r#"
            public class A {
                private tailrec fun foo(x: Double = 1.0): Double = 1.0
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn vararg_argument_should_report_incorrectly_ordered_modifiers() {
        assert_eq!(count("class Foo(vararg private val strings: String) {}"), 1);
    }

    #[test]
    fn vararg_argument_should_not_report_correctly_ordered_modifiers() {
        assert_eq!(count("class Foo(private vararg val strings: String) {}"), 0);
    }

    #[test]
    fn fun_interface_should_not_report_correctly_ordered_modifiers() {
        let code = r#"
            private fun interface LoadMoreCallback {
                fun loadMore(): Boolean
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn value_class_should_not_report_correctly_ordered_modifiers() {
        let code = r#"
            @JvmInline
            private value class Foo(val bar: Int)
        "#;
        assert_eq!(count(code), 0);
    }
}
