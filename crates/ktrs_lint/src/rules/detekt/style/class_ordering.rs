//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ClassOrdering.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::{is_declaration, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassOrdering",
            rule_set: "style",
            description: "Class contents should be in this order: Property declarations/initializer blocks; secondary constructors; \
                method declarations then companion objects.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ClassOrdering { meta: meta.clone() }),
    }
}

struct ClassOrdering {
    meta: RuleMeta,
}

/// `toSection()`: priority 0..=3, or none for declarations irrelevant to ordering (e.g. nested classes).
fn section(t: &SyntaxTree, decl: NodeId) -> Option<u8> {
    match t.kind(decl) {
        PROPERTY | CLASS_INITIALIZER => Some(0),
        SECONDARY_CONSTRUCTOR => Some(1),
        FUN => Some(2),
        OBJECT_DECLARATION if t.is_companion(decl) => Some(3),
        _ => None,
    }
}

fn section_description(priority: u8) -> &'static str {
    match priority {
        0 => "property declarations and initializer blocks",
        1 => "secondary constructors",
        2 => "method declarations",
        _ => "companion object",
    }
}

/// `KtDeclaration.toDescription()` (`$name` prints `null` for a missing name).
fn description(t: &SyntaxTree, decl: NodeId) -> String {
    match t.kind(decl) {
        PROPERTY => format!("property `{}`", t.name(decl).unwrap_or("null")),
        CLASS_INITIALIZER => "initializer blocks".to_owned(),
        SECONDARY_CONSTRUCTOR => "secondary constructor".to_owned(),
        FUN => format!("method `{}()`", t.name(decl).unwrap_or("null")),
        OBJECT_DECLARATION if t.is_companion(decl) => "companion object".to_owned(),
        _ => String::new(),
    }
}

impl Rule for ClassOrdering {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &body in ctx.nodes(CLASS_BODY) {
            let declarations: Vec<NodeId> = t.children(body).filter(|c| is_declaration(t.kind(*c))).collect();
            let with_sections: Vec<(NodeId, u8)> = declarations.iter().filter_map(|d| section(t, *d).map(|s| (*d, s))).collect();
            if with_sections.is_empty() {
                continue;
            }
            // Longest non-decreasing subsequence of section priorities (detekt's O(n^2) DP, same tie-breaking).
            let n = with_sections.len();
            let mut dp = vec![1usize; n];
            let mut back: Vec<usize> = (0..n).collect();
            for i in 0..n {
                for j in 0..i {
                    if with_sections[i].1 >= with_sections[j].1 && dp[i] < dp[j] + 1 {
                        dp[i] = dp[j] + 1;
                        back[i] = j;
                    }
                }
            }
            // `maxByOrNull` returns the first maximum.
            let mut index = (0..n).fold(0, |best, i| if dp[i] > dp[best] { i } else { best });
            let mut increasing_idx = Vec::new();
            loop {
                increasing_idx.push(index);
                let old = index;
                index = back[index];
                if index == old {
                    break;
                }
            }
            increasing_idx.reverse();
            let increasing: Vec<(NodeId, u8)> = increasing_idx.iter().map(|i| with_sections[*i]).collect();
            let violating = (0..n).filter(|i| !increasing_idx.contains(i)).map(|i| with_sections[i]);
            for (decl, priority) in violating {
                // Increasing declarations located before the violating one.
                let before = increasing.iter().take_while(|(d, _)| d.0 < decl.0);
                let anchor = match before.clone().find(|(_, p)| *p > priority) {
                    Some(a) => Some(("before", a.1)),
                    None => increasing.iter().rev().find(|(_, p)| *p < priority).map(|a| ("after", a.1)),
                };
                let Some((direction, anchor_priority)) = anchor else { continue };
                let message =
                    format!("{} should be declared {direction} {}.", description(t, decl), section_description(anchor_priority));
                ctx.report(decl, message);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ClassOrderingSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn sorted_messages(code: &str) -> Vec<String> {
        let mut m: Vec<String> = messages(&lint(super::provider(), &trim_indent(code))).into_iter().map(str::to_owned).collect();
        m.sort();
        m
    }

    count_case!(does_not_report_when_class_contents_are_in_expected_order_with_property_first, "", r#"
        class InOrder(private val x: String) {
            val y = x

            init {
                check(x == "yes")
            }

            constructor(z: Int): this(z.toString())

            fun returnX() = x

            companion object {
                const val IMPORTANT_VALUE = 3
            }
        }
    "#, 0);
    count_case!(does_not_report_when_class_contents_are_in_expected_order_with_class_initializer_first, "", r#"
        class InOrder(private val x: String) {
            init {
                check(x == "yes")
            }

            val y = x

            constructor(z: Int): this(z.toString())

            fun returnX() = x

            companion object {
                const val IMPORTANT_VALUE = 3
            }
        }
    "#, 0);
    count_case!(does_not_report_when_class_is_empty_with_empty_body, "", "class InOrder {\n}", 0);
    count_case!(does_not_report_when_class_is_empty_with_out_body, "", "class InOrder", 0);
    count_case!(does_not_report_when_class_has_some_order_multiple_properties, "", r#"
        class InOrder {
            val y1 = 1
            val y2 = 2
            val y3 = 3
        }
    "#, 0);

    #[test]
    fn reports_when_class_initializer_block_is_out_of_order() {
        let code = r#"
            class OutOfOrder(private val x: String) {
                val y = x

                constructor(z: Int): this(z.toString())

                init {
                    check(x == "yes")
                }

                fun returnX() = x

                companion object {
                    const val IMPORTANT_VALUE = 3
                }
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["initializer blocks should be declared before secondary constructors."]);
    }

    #[test]
    fn reports_when_secondary_constructor_is_out_of_order() {
        let code = r#"
            class OutOfOrder(private val x: String) {
                constructor(z: Int): this(z.toString())

                val y = x

                init {
                    check(x == "yes")
                }

                fun returnX() = x

                companion object {
                    const val IMPORTANT_VALUE = 3
                }
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["secondary constructor should be declared after property declarations and initializer blocks."]);
    }

    #[test]
    fn reports_when_method_is_out_of_order() {
        let code = r#"
            class OutOfOrder(private val x: String) {
                fun returnX() = x

                val y = x

                init {
                    check(x == "yes")
                }

                constructor(z: Int): this(z.toString())

                companion object {
                    const val IMPORTANT_VALUE = 3
                }
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["method `returnX()` should be declared after secondary constructors."]);
    }

    #[test]
    fn reports_when_companion_object_is_out_of_order() {
        let code = r#"
            class OutOfOrder(private val x: String) {
                val y = x

                init {
                    check(x == "yes")
                }

                constructor(z: Int): this(z.toString())

                companion object {
                    const val IMPORTANT_VALUE = 3
                }

                fun returnX() = x
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["method `returnX()` should be declared before companion object."]);
    }

    count_case!(does_not_report_nested_class_order, "", r#"
        class OutOfOrder(private val x: String) {
            val y = x

            init {
                check(x == "yes")
            }

            constructor(z: Int): this(z.toString())

            class Nested {
                fun foo() = 2
            }

            fun returnX() = x
        }
    "#, 0);
    count_case!(does_not_report_anonymous_object_order, "", r#"
        class OutOfOrder(private val x: String) {
            val y = x

            init {
                check(x == "yes")
            }

            constructor(z: Int): this(z.toString())

            object AnonymousObject {
                fun foo() = 2
            }

            fun returnX() = x
        }
    "#, 0);

    const THREE_MISORDERS: [&str; 3] = [
        "method `returnX()` should be declared before companion object.",
        "property `y` should be declared before companion object.",
        "secondary constructor should be declared before companion object.",
    ];

    #[test]
    fn report_all_issues_with_interleaving_nested_class() {
        let code = r#"
            class MultipleMisorders(private val x: String) {
                companion object {
                    const val IMPORTANT_VALUE = 3
                }

                class Nested { }

                fun returnX() = x

                class Nested2 { }

                constructor(z: Int): this(z.toString())

                class Nested3 { }

                val y = x
            }
        "#;
        assert_eq!(sorted_messages(code), THREE_MISORDERS);
    }

    #[test]
    fn does_report_all_issues_in_a_class_with_multiple_misorderings() {
        let code = r#"
            class MultipleMisorders(private val x: String) {
                companion object {
                    const val IMPORTANT_VALUE = 3
                }

                fun returnX() = x

                constructor(z: Int): this(z.toString())

                val y = x
            }
        "#;
        assert_eq!(sorted_messages(code), THREE_MISORDERS);
    }

    #[test]
    fn does_report_before_issue_when_lowest_sections_comes_after_longest_change() {
        let code = r#"
            class SingleMisOrderAtFirst(private val x: String) {
                companion object {
                    const val IMPORTANT_VALUE = 3
                }
                val y = x
                init {
                    println(y)
                }
                constructor(z: Int): this(z.toString())
                fun returnX() = x
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["companion object should be declared after method declarations."]);
    }

    #[test]
    fn issue_7407_does_report_before_issue_when_there_is_not_lower_section_above_violating_section() {
        let code = r#"
            class ExampleClass {
                var var1 = 1
                fun bar() {

                }
                var var2 = 2
                init {
                    /* no-op */
                }

                companion object {
                    /* no-op */
                }
            }
        "#;
        assert_eq!(sorted_messages(code), vec!["method `bar()` should be declared after property declarations and initializer blocks."]);
    }
}
