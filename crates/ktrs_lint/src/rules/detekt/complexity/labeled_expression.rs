//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/LabeledExpression.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LabeledExpression",
            rule_set: "complexity",
            description: "Expression with labels increase complexity and affect maintainability.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let ignored_labels = config
                .str_list_or("ignoredLabels", &[])
                .into_iter()
                .map(|l| {
                    let l = l.strip_prefix('*').unwrap_or(&l);
                    l.strip_suffix('*').unwrap_or(l).to_lowercase()
                })
                .collect();
            Box::new(LabeledExpression { meta: meta.clone(), ignored_labels })
        },
    }
}

struct LabeledExpression {
    meta: RuleMeta,
    /// Lowercased, for `labelName.contains(it, ignoreCase = true)`.
    ignored_labels: Vec<String>,
}

/// psiUtil `containingClass()`: the closest enclosing `KtClass` (enum entries included,
/// objects skipped).
fn containing_class(t: &SyntaxTree, element: NodeId) -> Option<NodeId> {
    t.strict_parent_of_kinds(element, &[CLASS, ENUM_ENTRY])
}

/// `isNotReferencingOuterClass(this@label)`: the label names none of the enclosing classes the
/// expression may legitimately refer to with a label.
fn is_not_referencing_outer_class(t: &SyntaxTree, expression: NodeId, label_name: &str) -> bool {
    let Some(containing) = containing_class(t, expression) else {
        return false;
    };
    // An inner class may only name itself from an extension function, where `this` is the receiver.
    let allowed_to_reference_containing = !t.has_modifier(containing, INNER_KEYWORD)
        || t.strict_parent_of_kinds(expression, &[FUN]).is_some_and(|f| t.receiver_type_reference(f).is_some());
    if allowed_to_reference_containing && t.name(containing) == Some(label_name) {
        return false;
    }
    let mut outer = containing_class(t, containing);
    while let Some(c) = outer {
        if t.name(c) == Some(label_name) {
            return false;
        }
        outer = containing_class(t, c);
    }
    true
}

impl Rule for LabeledExpression {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        if !ctx.text().contains('@') {
            return;
        }
        // `KtExpressionWithLabel` kinds.
        for kind in [RETURN, BREAK, CONTINUE, THIS_EXPRESSION, SUPER_EXPRESSION, LABELED_EXPRESSION] {
            for &expression in ctx.nodes(kind) {
                // `getTargetLabel()` and its `getReferencedName()`.
                let Some(label) = t.first_child_of_kind(expression, LABEL_QUALIFIER).and_then(|q| t.first_child_of_kind(q, LABEL)) else {
                    continue;
                };
                let Some(label_name) = t.target_label(expression) else {
                    continue;
                };
                if kind == THIS_EXPRESSION && !is_not_referencing_outer_class(t, expression, label_name) {
                    continue;
                }
                let lowercase_name = label_name.to_lowercase();
                if self.ignored_labels.iter().all(|l| !lowercase_name.contains(l.as_str())) {
                    ctx.report(label, self.meta.description);
                }
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/LabeledExpressionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, starts, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_break_and_continue_labels() {
        let code = r#"
            fun f() {
                loop@ for (i in 1..3) {
                    for (j in 1..3) {
                        if (j == 4) break@loop
                        if (j == 5) continue@loop
                    }
                }
            }
        "#;
        assert_eq!(count(code), 3);
    }

    #[test]
    fn reports_implicit_return_label() {
        let code = r#"
            fun f(range: IntRange) {
                range.forEach {
                    if (it == 5) return@forEach
                    println(it)
                }
            }
        "#;
        assert_eq!(starts(&lint(super::provider(), &trim_indent(code))), vec![(3, 28)]);
    }

    #[test]
    fn reports_explicit_return_label() {
        let code = r#"
            fun f(range: IntRange) {
                range.forEach label@{
                    if (it == 5) return@label
                    println(it)
                }
            }
        "#;
        assert_eq!(count(code), 2);
    }

    #[test]
    fn reports_labels_referencing_inner_and_outer_class() {
        let code = r#"
            class Outer {
                inner class Inner {
                    fun f() {
                        val i = this@Inner
                        emptyList<Int>().forEach Outer@{
                            // references forEach label and not outer class
                            if (it == 5) return@Outer
                            println(it)
                        }
                    }
                }
            }
        "#;
        assert_eq!(count(code), 3);
    }

    #[test]
    fn does_not_report_inner_class_referencing_outer_class() {
        let code = r#"
            class Outer {
                inner class Inner {
                    fun f() {
                        print(this@Outer)
                    }
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_inner_class_referencing_outer_class_in_extension_function() {
        let code = r#"
            class Outer {
                inner class Inner {
                    fun Int.f() {
                        print(this@Inner)
                        print(this@Outer)
                    }
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_class_referencing_outer_class_in_extension_function() {
        let code = r#"
            class Outer {
                class Nested {
                    fun Int.f() {
                        print(this@Nested)
                    }
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_inner_classes_referencing_outer_class_in_extension_function() {
        let code = r#"
            class Outer {
                inner class Inner {
                    inner class InnerInner {
                        fun f() {
                            print(this@Outer)
                            print(this@Inner)
                        }
                        fun Int.f() {
                            print(this@Inner)
                            print(this@InnerInner)
                        }
                    }
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_excluded_label() {
        let code = r#"
            fun f() {
                loop@ for (i in 1..5) {}
            }
        "#;
        assert!(lint_with(super::provider(), "ignoredLabels: ['loop']", &trim_indent(code)).is_empty());
    }

    #[test]
    fn does_not_report_excluded_label_config_with_leading_and_trailing_wildcard() {
        let code = r#"
            fun f() {
                loop@ for (i in 1..5) {}
            }
        "#;
        assert!(lint_with(super::provider(), "ignoredLabels: ['*loop*', 'other']", &trim_indent(code)).is_empty());
    }
}
