//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ProtectedMemberInFinalClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Member with protected visibility in final class is private. Consider using private or internal as modifier.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ProtectedMemberInFinalClass",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ProtectedMemberInFinalClass { meta: meta.clone() }),
    }
}

struct ProtectedMemberInFinalClass {
    meta: RuleMeta,
}

impl Rule for ProtectedMemberInFinalClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitClass` is also called for enum entries (`KtEnumEntry` is a `KtClass`).
        for kind in [CLASS, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                let is_final = !t.is_abstract(class) && !t.is_open(class) && !t.is_sealed(class) && !t.is_enum(class);
                if !is_final {
                    continue;
                }
                // The declaration visitor does not recurse; companion objects are visited both
                // as body declarations and as companion objects (reported twice, like detekt).
                let primary = t.primary_constructor(class);
                let declarations = t.body_declarations(class);
                let companions = t.companion_objects(class);
                for d in primary.into_iter().chain(declarations).chain(companions) {
                    check_declaration(ctx, d);
                }
            }
        }
    }
}

fn check_declaration(ctx: &mut FileContext<'_>, d: NodeId) {
    let t = ctx.tree;
    let is_jvm_finalize_function = t.kind(d) == FUN && t.is_jvm_finalize_function(d);
    if t.is_protected(d) && !t.is_override(d) && !is_jvm_finalize_function {
        ctx.report(d, DESCRIPTION);
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ProtectedMemberInFinalClassSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, starts, trim_indent};

    fn starts_of(code: &str) -> Vec<(u32, u32)> {
        starts(&lint(super::provider(), &trim_indent(code)))
    }

    #[test]
    fn reports_a_protected_field_in_a_final_class() {
        let code = r#"
            class Foo {
                protected var i1 = 0
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 5)]);
    }

    #[test]
    fn reports_a_protected_constructor_in_a_final_class() {
        let code = r#"
            class Foo {
                var i1: Int = 0
                protected constructor(i1: Int) : super() {
                    this.i1 = i1
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(3, 5)]);
    }

    #[test]
    fn reports_a_protected_function_in_a_final_class() {
        let code = r#"
            class Foo {
                protected fun function() {}
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 5)]);
    }

    #[test]
    fn reports_an_inner_class_with_a_protected_field_in_a_final_class() {
        let code = r#"
            class Foo {
                inner class InnerClass2 {
                    protected val i = 0
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(3, 9)]);
    }

    #[test]
    fn reports_a_protected_inner_class_with_a_protected_field_in_a_final_class() {
        let code = r#"
            class Fee {
                protected inner class YetAnotherInnerClass {
                    protected val i = 0
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 5), (3, 9)]);
    }

    #[test]
    fn reports_a_protected_companion_object_in_a_final_class() {
        let code = r#"
            class Foo {
                protected companion object {
                    protected class A {
                        protected var x = 0
                    }
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 5), (2, 5), (4, 13)]);
    }

    #[test]
    fn reports_a_protected_companion_object_in_an_nested_class() {
        let code = r#"
            abstract class Foo {
                protected companion object {
                    protected class A {
                        protected var x = 0
                    }
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(4, 13)]);
    }

    #[test]
    fn reports_a_protected_field_object_in_a_final_inner_class() {
        let code = r#"
            open class OpenClass {
                inner class InnerClass {
                    protected val i = 0
                }
            }
        "#;
        assert_eq!(starts_of(code), vec![(3, 9)]);
    }

    #[test]
    fn reports_a_protected_primary_constructor_in_a_final_class() {
        let code = "class FinalClassWithProtectedConstructor protected constructor()";
        assert_eq!(starts_of(code), vec![(1, 42)]);
    }

    #[test]
    fn reports_a_protected_method_named_finalize_if_id_does_not_match_jvm_signuatre_in_a_final_class() {
        let code = r#"
            class MyFinalizable {
                 protected fun finalize(parameter: String) { // note parameters are not empty

                 }
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 6)]);
    }

    #[test]
    fn reports_a_protected_property_named_finalize_in_a_final_class() {
        let code = r#"
            class MyFinalizable {
                 protected val finalize get() = "hello world"
            }
        "#;
        assert_eq!(starts_of(code), vec![(2, 6)]);
    }

    #[test]
    fn does_not_report_non_protected_members_in_final_class() {
        let code = r#"
            abstract class BaseClass
            class Foo : BaseClass() {
                private val i = 0
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_fields() {
        let code = r#"
            abstract class BaseClass {
                protected abstract val abstractProp : Int
            }
            class Foo : BaseClass() {
                // should not report protected = private visibility
                protected override val abstractProp = 0
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_functions() {
        let code = r#"
            abstract class BaseClass {
                protected abstract fun abstractFunction()
            }
            class Foo : BaseClass() {
                // should not report protected = private visibility
                protected override fun abstractFunction() {
                }
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_protected_definitions_in_abstract_class() {
        let code = r#"
            abstract class BaseClass {
                protected abstract val abstractProp: Int
                protected abstract fun abstractFunction()

                protected object InnerObject
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_protected_definitions_in_sealed_class() {
        let code = r#"
            sealed class SealedClass {
                protected fun a() {}
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_protected_definitions_in_enum_class() {
        let code = r#"
            enum class EnumClass {
                ;
                protected fun foo() {}
            }
        "#;
        assert!(starts_of(code).is_empty());
    }

    #[test]
    fn does_not_report_protected_definitions_of_finalize_method() {
        let code = r#"
            class MyFinalizable {
                 protected fun finalize() {

                 }
            }
        "#;
        assert!(starts_of(code).is_empty());
    }
}
