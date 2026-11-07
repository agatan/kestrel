//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/MethodOverloading.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::borrow::Cow;
use std::collections::HashMap;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MethodOverloading",
            rule_set: "complexity",
            description: "Methods which are overloaded often might be harder to maintain. Furthermore, these methods are tightly coupled. Refactor these methods and try to use optional parameters.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(MethodOverloading { meta: meta.clone(), allowed_overloads: config.int_or("allowedOverloads", 6) }),
    }
}

struct MethodOverloading {
    meta: RuleMeta,
    allowed_overloads: i64,
}

/// `OverloadedMethodVisitor.visitMethod`: counts `function` under its name (prefixed with the
/// receiver type for extensions), skipping unnamed functions and overrides in enum entries.
fn visit_method<'a>(t: &'a SyntaxTree, methods: &mut HashMap<Cow<'a, str>, i64>, function: NodeId) {
    let Some(name) = t.name(function) else { return };
    // `containingClass() is KtEnumEntry`: the closest enclosing `KtClass` (enum entries included).
    let in_enum_entry = t.strict_parent_of_kinds(function, &[CLASS, ENUM_ENTRY]).is_some_and(|c| t.kind(c) == ENUM_ENTRY);
    if in_enum_entry && t.is_override(function) {
        return;
    }
    let key = match t.receiver_type_reference(function) {
        Some(receiver) => Cow::Owned(format!("{}.{name}", t.node_text(receiver))),
        None => Cow::Borrowed(name),
    };
    *methods.entry(key).or_insert(0) += 1;
}

impl MethodOverloading {
    /// `reportIfAllowedNumberExceeded(entity)` with `Entity.atName(element)` or, for the file,
    /// `Entity.atPackageOrFirstDecl`.
    fn report_exceeded(&self, ctx: &mut FileContext<'_>, methods: HashMap<Cow<'_, str>, i64>, element: NodeId, range: (u32, u32)) {
        for (name, value) in methods {
            if value > self.allowed_overloads {
                ctx.report_range(element, range.0, range.1, format!("The method '{name}' is overloaded {value} times."));
            }
        }
    }
}

impl Rule for MethodOverloading {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;

        let mut methods = HashMap::new();
        for f in t.children_of_kind(NodeId::ROOT, FUN) {
            visit_method(t, &mut methods, f);
        }
        let package = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE).or_else(|| t.first_child(NodeId::ROOT));
        if let Some(package) = package {
            let n = t.node(package);
            self.report_exceeded(ctx, methods, package, (n.start, n.end));
        }

        // `visitClassOrObject` (enum entries are `KtClass`es too).
        for kind in [CLASS, OBJECT_DECLARATION, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                let Some(body) = t.class_body(class) else {
                    continue;
                };
                let mut methods = HashMap::new();
                for f in t.children_of_kind(body, FUN) {
                    visit_method(t, &mut methods, f);
                }
                for entry in t.children_of_kind(body, ENUM_ENTRY) {
                    if let Some(entry_body) = t.class_body(entry) {
                        for f in t.children_of_kind(entry_body, FUN) {
                            visit_method(t, &mut methods, f);
                        }
                    }
                }
                let n = t.node(t.name_or_self(class));
                self.report_exceeded(ctx, methods, class, (n.start, n.end));
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/MethodOverloadingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    const CONFIG: &str = "allowedOverloads: 2";

    fn count(code: &str) -> usize {
        lint_with(super::provider(), CONFIG, &trim_indent(code)).len()
    }

    #[test]
    fn reports_overloaded_methods_which_exceed_the_threshold() {
        let code = r#"
            class Test {
                fun x() {}
                fun x(i: Int) {}
                fun x(i: Int, j: Int) {}
            }
        "#;
        let findings = lint_with(super::provider(), CONFIG, &trim_indent(code));
        assert_eq!(messages(&findings), vec!["The method 'x' is overloaded 3 times."]);
    }

    #[test]
    fn reports_overloaded_top_level_methods_which_exceed_the_threshold() {
        let code = r#"
            fun x() {}
            fun x(i: Int) {}
            fun x(i: Int, j: Int) {}
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_overloaded_methods_which_do_not_exceed_the_threshold() {
        let code = r#"
            class Test {
                fun x() { }
                fun x(i: Int) { }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_extension_methods_with_a_different_receiver() {
        let code = r#"
            fun Boolean.foo() {}
            fun Int.foo() {}
            fun Long.foo() {}
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_extension_methods_with_the_same_receiver() {
        let code = r#"
            fun Int.foo() {}
            fun Int.foo(i: Int) {}
            fun Int.foo(i: String) {}
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_nested_overloaded_methods_which_exceed_the_threshold() {
        let code = r#"
            class Outer {
                internal class Inner {
                    fun f() {}
                    fun f(i: Int) {}
                    fun f(i: Int, j: Int) {}
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_nested_overloaded_methods_which_do_not_exceed_the_threshold() {
        let code = r#"
            class Outer {

                fun f() {}

                internal class Inner {
                    fun f(i: Int) {}
                    fun f(i: Int, j: Int) {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_overloaded_methods_inside_an_object_which_exceed_the_threshold() {
        let code = r#"
            object Test {
                fun f() {}
                fun f(i: Int) {}
                fun f(i: Int, j: Int) {}
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_overloaded_methods_inside_an_object_which_do_not_exceed_the_threshold() {
        let code = r#"
            object Test {
                fun f() {}
                fun f(i: Int) {}
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_overloaded_methods_inside_a_companion_object_which_exceed_the_threshold() {
        let code = r#"
            class Test {
                companion object {
                    fun f() {}
                    fun f(i: Int) {}
                    fun f(i: Int, j: Int) {}
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_overloaded_methods_in_a_companion_object_that_do_not_exceed_the_threshold() {
        let code = r#"
            class Test {
                companion object {
                    fun f() {}
                    fun f(i: Int) {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_overloaded_methods_in_classes_or_objects_that_do_not_exceed_the_threshold() {
        let code = r#"
            class Test {

                fun f() {}

                companion object {
                    fun f() {}
                    fun f(i: Int) {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_overloaded_methods_inside_an_anonymous_object_expression() {
        let code = r#"
            class A {
                fun f() {
                    object : Runnable {
                        override fun run() {}
                        fun run(i: Int) {}
                        fun run(i: Int, j: Int) {}
                    }
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_overridden_methods_inside_enum_entries() {
        let code = r#"
            enum class Test {
                E1 {
                    override fun f() {}
                },
                E2 {
                    override fun f() {}
                },
                E3 {
                    override fun f() {}
                };

                abstract fun f()
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_overloaded_methods_in_enum_entry() {
        let code = r#"
            enum class Test {
                E {
                    fun f(i: Int) {}
                    fun f(i: Int, j: Int) {}
                };
                fun f() {}
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_overloaded_methods_in_enum_class() {
        let code = r#"
            enum class Test {
                E;

                fun f() {}
                fun f(i: Int) {}
                fun f(i: Int, j: Int) {}
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_a_class_without_a_body() {
        assert_eq!(count("class A"), 0);
    }

    #[test]
    fn does_not_report_a_method_that_has_exactly_the_allowed_overloads() {
        let code = r#"
             class Test {
                 fun f(i: Int) {}
                 fun f(i: Int, j: Int) {}
             }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_overloaded_local_functions() {
        let code = r#"
            fun top() {
                fun f() {}
                fun f(i: Int) {}
                fun f(i: Int, j: Int) {}
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
