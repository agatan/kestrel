//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/TooManyFunctions.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::{name_or_null, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DEFAULT_THRESHOLD: i64 = 11;
const DEPRECATED: &str = "Deprecated";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TooManyFunctions",
            rule_set: "complexity",
            description: "Too many functions inside a/an file/class/object/interface always indicate a violation of the single responsibility principle. Maybe the file/class/object/interface wants to manage too many things at once. Extract functionality which clearly belongs together.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(TooManyFunctions {
                meta: meta.clone(),
                allowed_functions_per_file: config.int_or("allowedFunctionsPerFile", DEFAULT_THRESHOLD),
                allowed_functions_per_class: config.int_or("allowedFunctionsPerClass", DEFAULT_THRESHOLD),
                allowed_functions_per_interface: config.int_or("allowedFunctionsPerInterface", DEFAULT_THRESHOLD),
                allowed_functions_per_object: config.int_or("allowedFunctionsPerObject", DEFAULT_THRESHOLD),
                allowed_functions_per_enum: config.int_or("allowedFunctionsPerEnum", DEFAULT_THRESHOLD),
                ignore_deprecated: config.bool_or("ignoreDeprecated", false),
                ignore_private: config.bool_or("ignorePrivate", false),
                ignore_internal: config.bool_or("ignoreInternal", false),
                ignore_overridden: config.bool_or("ignoreOverridden", false),
                ignore_annotated_functions: config.str_list_or("ignoreAnnotatedFunctions", &[]),
            })
        },
    }
}

struct TooManyFunctions {
    meta: RuleMeta,
    allowed_functions_per_file: i64,
    allowed_functions_per_class: i64,
    allowed_functions_per_interface: i64,
    allowed_functions_per_object: i64,
    allowed_functions_per_enum: i64,
    ignore_deprecated: bool,
    ignore_private: bool,
    ignore_internal: bool,
    ignore_overridden: bool,
    ignore_annotated_functions: Vec<String>,
}

impl TooManyFunctions {
    fn is_ignored_function(&self, t: &SyntaxTree, function: NodeId) -> bool {
        (self.ignore_deprecated && t.has_annotation(function, &[DEPRECATED]))
            || (self.ignore_private && t.is_private(function))
            || (self.ignore_internal && t.is_internal(function))
            || (self.ignore_overridden && t.is_override(function))
            || self.ignore_annotated_functions.iter().any(|a| t.has_annotation(function, &[a.as_str()]))
    }

    /// `calcFunctions`: the not ignored named functions declared in the body.
    fn calc_functions(&self, t: &SyntaxTree, class_or_object: NodeId) -> i64 {
        match t.class_body(class_or_object) {
            Some(body) => t.children_of_kind(body, FUN).filter(|f| !self.is_ignored_function(t, *f)).count() as i64,
            None => 0,
        }
    }
}

impl Rule for TooManyFunctions {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;

        let amount_of_top_level_functions =
            t.children_of_kind(NodeId::ROOT, FUN).filter(|f| !self.is_ignored_function(t, *f)).count() as i64;
        if amount_of_top_level_functions > self.allowed_functions_per_file {
            let file_name = std::path::Path::new(ctx.path).file_name().map_or(ctx.path.into(), |n| n.to_string_lossy());
            let msg = format!(
                "File '{file_name}' with '{amount_of_top_level_functions}' functions detected. The maximum allowed functions per file is set to '{}'",
                self.allowed_functions_per_file
            );
            // `Entity.atPackageOrFirstDecl(file)`.
            if let Some(package) = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE).or_else(|| t.first_child(NodeId::ROOT)) {
                ctx.report(package, msg);
            }
        }

        // `visitNamedFunction` does not call `super`, so classes and objects inside functions are
        // never visited. Enum entries are `KtClass`es (`visitClass`).
        for kind in [CLASS, ENUM_ENTRY, OBJECT_DECLARATION] {
            for &class in ctx.nodes(kind) {
                if t.ancestor_of_kind(class, FUN).is_some() {
                    continue;
                }
                let amount = self.calc_functions(t, class);
                let name = name_or_null(ctx, class);
                let msg = if kind == OBJECT_DECLARATION {
                    (amount > self.allowed_functions_per_object).then(|| {
                        format!(
                            "Object '{name}' with '{amount}' functions detected. The maximum allowed functions per object is set to '{}'",
                            self.allowed_functions_per_object
                        )
                    })
                } else if t.is_interface(class) {
                    (amount > self.allowed_functions_per_interface).then(|| {
                        format!(
                            "Interface '{name}' with '{amount}' functions detected. The maximum allowed functions per interface is set to '{}'",
                            self.allowed_functions_per_interface
                        )
                    })
                } else if t.is_enum(class) {
                    (amount > self.allowed_functions_per_enum).then(|| {
                        format!(
                            "Enum class '{name}' with '{amount}' functions detected. The maximum allowed functions per enum class is set to '{}'",
                            self.allowed_functions_per_enum
                        )
                    })
                } else {
                    (amount > self.allowed_functions_per_class).then(|| {
                        format!(
                            "Class '{name}' with '{amount}' functions detected. The maximum allowed functions per class is set to '{}'",
                            self.allowed_functions_per_class
                        )
                    })
                };
                if let Some(msg) = msg {
                    report_at_name(ctx, class, msg);
                }
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/TooManyFunctionsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, text_locations, trim_indent};

    const ALL_ONE: &str = "allowedFunctionsPerClass: 1\nallowedFunctionsPerEnum: 1\nallowedFunctionsPerFile: 1\nallowedFunctionsPerInterface: 1\nallowedFunctionsPerObject: 1";

    fn lint(config: &str, code: &str) -> Vec<crate::engine::Issue> {
        lint_with(super::provider(), config, &trim_indent(code))
    }

    #[test]
    fn finds_two_functions_in_class() {
        let code = r#"
            class A {
                fun a() = Unit
                fun b() = Unit
            }
        "#;
        assert_eq!(text_locations(&lint(ALL_ONE, code)), vec![(6, 7)]);
    }

    #[test]
    fn finds_two_functions_in_object() {
        let code = r#"
            object O {
                fun o() = Unit
                fun p() = Unit
            }
        "#;
        assert_eq!(text_locations(&lint(ALL_ONE, code)), vec![(7, 8)]);
    }

    #[test]
    fn finds_two_functions_in_interface() {
        let code = r#"
            interface I {
                fun i()
                fun j()
            }
        "#;
        assert_eq!(text_locations(&lint(ALL_ONE, code)), vec![(10, 11)]);
    }

    #[test]
    fn finds_two_functions_in_enum() {
        let code = r#"
            enum class E {
                A;
                fun e() {}
                fun f() {}
            }
        "#;
        assert_eq!(text_locations(&lint(ALL_ONE, code)), vec![(11, 12)]);
    }

    #[test]
    fn finds_two_functions_in_file() {
        let code = r#"
            fun f() = Unit
            fun g() = Unit
        "#;
        assert_eq!(lint(ALL_ONE, code).len(), 1);
    }

    #[test]
    fn finds_one_function_in_file_ignoring_other_declarations() {
        let code = r#"
            fun f1() = Unit
            class C
            object O
            fun f2() = Unit
            interface I
            enum class E
            fun f3() = Unit
        "#;
        assert_eq!(lint(ALL_ONE, code).len(), 1);
    }

    #[test]
    fn finds_two_functions_in_nested_class() {
        let code = r#"
            class A {
                class B {
                    fun a() = Unit
                    fun b() = Unit
                }
            }
        "#;
        assert_eq!(text_locations(&lint(ALL_ONE, code)), vec![(20, 21)]);
    }

    const DEPRECATED_CODE: &str = r#"
        @Deprecated("")
        fun f() {
        }
        @Deprecated("")
        fun g() {
        }

        class A {
            @Deprecated("")
            fun f() {
            }
            @Deprecated("")
            fun g() {
            }
        }
    "#;

    #[test]
    fn finds_all_deprecated_functions_per_default() {
        assert_eq!(lint(ALL_ONE, DEPRECATED_CODE).len(), 2);
    }

    #[test]
    fn finds_no_deprecated_functions() {
        let config = "allowedFunctionsPerClass: 1\nallowedFunctionsPerFile: 1\nignoreDeprecated: true";
        assert!(lint(config, DEPRECATED_CODE).is_empty());
    }

    const PRIVATE_CODE: &str = r#"
        class A {
            private fun f() {}
            private fun g() {}
        }
    "#;

    #[test]
    fn finds_the_private_function_per_default() {
        assert_eq!(lint(ALL_ONE, PRIVATE_CODE).len(), 1);
    }

    #[test]
    fn finds_no_private_functions() {
        let config = "allowedFunctionsPerClass: 1\nallowedFunctionsPerFile: 1\nignorePrivate: true";
        assert!(lint(config, PRIVATE_CODE).is_empty());
    }

    const INTERNAL_CODE: &str = r#"
        class A {
            internal fun f() {}
            internal fun g() {}
        }
    "#;

    #[test]
    fn finds_the_internal_function_per_default() {
        assert_eq!(lint(ALL_ONE, INTERNAL_CODE).len(), 1);
    }

    #[test]
    fn finds_no_internal_functions() {
        assert!(lint("allowedFunctionsPerClass: 1\nignoreInternal: true", INTERNAL_CODE).is_empty());
    }

    #[test]
    fn internal_functions_finds_private_functions() {
        assert_eq!(lint("allowedFunctionsPerClass: 1\nignoreInternal: true", PRIVATE_CODE).len(), 1);
    }

    #[test]
    fn should_not_report_when_file_has_no_public_functions() {
        let code = r#"
            class A {
                private fun a() = Unit
                private fun b() = Unit
                @Deprecated("")
                private fun c() = Unit
            }

            interface I {
                fun a() = Unit
                fun b() = Unit
            }

            class B : I {
                override fun a() = Unit
                override fun b() = Unit
            }
        "#;
        let config =
            "allowedFunctionsPerClass: 1\nallowedFunctionsPerFile: 1\nignorePrivate: true\nignoreDeprecated: true\nignoreOverridden: true";
        assert!(lint(config, code).is_empty());
    }

    const OVERRIDDEN_CODE: &str = r#"
        interface I1 {
            fun func1()
            fun func2()
        }

        class Foo : I1 {
            override fun func1() = Unit
            override fun func2() = Unit
        }
    "#;

    #[test]
    fn should_not_report_class_with_overridden_functions_if_ignore_overridden_is_enabled() {
        let config = "allowedFunctionsPerClass: 1\nallowedFunctionsPerFile: 1\nignoreOverridden: true";
        assert!(lint(config, OVERRIDDEN_CODE).is_empty());
    }

    #[test]
    fn should_count_overridden_functions_if_ignore_overridden_is_disabled() {
        let config = "allowedFunctionsPerClass: 1\nallowedFunctionsPerFile: 1\nignoreOverridden: false";
        assert_eq!(lint(config, OVERRIDDEN_CODE).len(), 1);
    }

    #[test]
    fn should_not_count_functions_included_in_ignore_annotated_functions() {
        let code = r#"
                annotation class Preview

                class A {
                    fun a() = Unit
                    @Preview
                    fun b() = Unit
                    @Preview
                    fun c() = Unit
                }
        "#;
        assert!(lint(&format!("{ALL_ONE}\nignoreAnnotatedFunctions: ['Preview']"), code).is_empty());
    }

    #[test]
    fn should_trigger_when_there_are_too_many_non_annotated_functions() {
        let code = r#"
                annotation class Preview

                class A {
                    fun a() = Unit
                    fun b() = Unit
                    @Preview
                    fun c() = Unit
                    @Preview
                    fun d() = Unit
                }
        "#;
        assert_eq!(lint(&format!("{ALL_ONE}\nignoreAnnotatedFunctions: ['Preview']"), code).len(), 1);
    }

    #[test]
    fn should_suppress_too_many_functions_rule_on_class_level() {
        let code = r#"
            @Suppress("TooManyFunctions")
            class OneIsTooMany {
                fun f() {}
            }
        "#;
        assert!(lint("thresholdInClasses: 0", code).is_empty());
    }
}
