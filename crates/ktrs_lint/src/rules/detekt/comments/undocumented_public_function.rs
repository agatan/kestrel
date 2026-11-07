//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/UndocumentedPublicFunction.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::kdoc::doc_comment;
use super::util::{is_public, is_public_not_overridden, name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UndocumentedPublicFunction",
            rule_set: "comments",
            description: "Public functions require documentation.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UndocumentedPublicFunction {
                meta: meta.clone(),
                search_protected_function: config.bool_or("searchProtectedFunction", false),
            })
        },
    }
}

struct UndocumentedPublicFunction {
    meta: RuleMeta,
    search_protected_function: bool,
}

impl Rule for UndocumentedPublicFunction {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            // `visitNamedFunction` does not call super: functions nested in functions are not visited.
            // (`funKeyword == null && isLocal` cannot hold for parsed functions.)
            if t.ancestor_of_kind(f, FUN).is_some() || doc_comment(t, f).is_some() {
                continue;
            }
            let protected = self.search_protected_function;
            let classes_public = t
                .ancestors(f)
                .filter(|a| matches!(t.kind(*a), CLASS | OBJECT_DECLARATION | ENUM_ENTRY))
                .all(|c| is_public(t, c) || protected && t.is_protected(c));
            if classes_public && is_public_not_overridden(t, f, protected) {
                let message = format!("The function {} is missing documentation.", name_as_safe_name(t, f));
                report_at_name(ctx, f, message);
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/UndocumentedPublicFunctionSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;

    count_case!(reports_undocumented_public_functions, "", "fun noComment1() {}", 1);
    count_case!(reports_undocumented_public_function_in_object, "", r#"
        object Test {
            fun noComment1() {}
        }
    "#, 1);
    count_case!(reports_undocumented_public_function_in_nested_object, "", r#"
        class Test {
            object Test2 {
                fun noComment1() {}
            }
        }
    "#, 1);
    count_case!(reports_undocumented_public_functions_in_companion_object, "", r#"
        class Test {
            companion object {
                fun noComment1() {}
                public fun noComment2() {}
            }
        }
    "#, 2);
    count_case!(reports_undocumented_public_function_in_an_interface, "", r#"
        interface Test {
            fun noComment1()
        }
    "#, 1);
    count_case!(does_not_report_documented_public_function, "", r#"
        /**
         * Comment
         */
        fun commented1() {}
    "#, 0);
    count_case!(does_not_report_documented_public_function_in_class, "", r#"
        class Test {
            /**
             *
             */
            fun commented() {}
        }
    "#, 0);
    count_case!(does_not_report_undocumented_internal_and_private_function, "", r#"
        class Test {
            internal fun no1(){}
            private fun no2(){}
        }
    "#, 0);
    count_case!(does_not_report_undocumented_nested_function, "", r#"
        /**
         * Comment
         */
        fun commented() {
            fun iDontNeedDoc() {}
        }
    "#, 0);
    count_case!(does_not_report_public_functions_in_internal_class, "", r#"
        internal class NoComments {
            fun nope1() {}
            public fun nope2() {}
        }
    "#, 0);
    count_case!(does_not_report_public_functions_in_private_class, "", r#"
        private class NoComments {
            fun nope1() {}
            public fun nope2() {}
        }
    "#, 0);
    count_case!(does_not_report_public_functions_in_private_object, "", r#"
        private object Test {
            fun noComment1() {}
        }
    "#, 0);
    count_case!(does_not_report_protected_functions_by_default, "", r#"
        open class Test {
            protected fun noComment1() {}
        }
    "#, 0);
    count_case!(reports_protected_functions_if_configured, "searchProtectedFunction: true", r#"
        open class Test {
            protected fun noComment1() {}
        }
    "#, 1);
    count_case!(nested_class_does_not_report_public_functions_in_internal_interface, "", r#"
        internal interface Foo {
            interface Bar {
                fun f() {
                }
            }
        }
    "#, 0);
    count_case!(nested_class_does_not_report_public_functions_in_private_class, "", r#"
        class Foo {
            private class Bar {
                class Baz {
                    fun f() {
                    }
                }
            }
        }
    "#, 0);
    count_case!(nested_class_does_not_report_public_functions_in_private_object, "", r#"
        private object Foo {
            class Bar {
                fun f() {
                }
            }
        }
    "#, 0);
}
