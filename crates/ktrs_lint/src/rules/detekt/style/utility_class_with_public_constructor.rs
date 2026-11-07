//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UtilityClassWithPublicConstructor.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UtilityClassWithPublicConstructor",
            rule_set: "style",
            description: "The class declaration is unnecessary because it only contains utility functions. An object declaration should be used instead.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UtilityClassWithPublicConstructor { meta: meta.clone() }),
    }
}

struct UtilityClassWithPublicConstructor {
    meta: RuleMeta,
}

impl Rule for UtilityClassWithPublicConstructor {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitClass` is also called for enum entries (`KtEnumEntry` is a `KtClass`).
        for kind in [CLASS, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                if !can_be_checked_for_utility_class(t, class) || !has_only_utility_class_members(t, &t.body_declarations(class)) {
                    continue;
                }
                let name = t.name(class).unwrap_or("<no name provided>");
                if has_constructor_without_parameters(t, class, true) {
                    ctx.report(class, format!("The class {name} only contains utility functions. Consider defining it as an object."));
                } else if t.is_open(class) && has_constructor_without_parameters(t, class, false) {
                    ctx.report(class, format!("The utility class {name} should be final."));
                }
            }
        }
    }
}

fn can_be_checked_for_utility_class(t: &SyntaxTree, class: NodeId) -> bool {
    !t.is_interface(class) && t.super_type_list_entries(class).is_empty() && !t.is_annotation_class(class) && !t.is_sealed(class)
}

fn has_only_utility_class_members(t: &SyntaxTree, declarations: &[NodeId]) -> bool {
    if declarations.is_empty() {
        return false;
    }
    let mut contains_companion_object = false;
    let mut is_utility_class_candidate = true;
    for &d in declarations {
        if t.is_companion(d) {
            contains_companion_object = true;
        } else if !matches!(t.kind(d), SECONDARY_CONSTRUCTOR | CLASS_INITIALIZER) {
            is_utility_class_candidate = false;
        }
    }
    contains_companion_object && is_utility_class_candidate
}

fn has_constructor_without_parameters(t: &SyntaxTree, class: NodeId, public_modifier: bool) -> bool {
    if let Some(primary) = t.primary_constructor(class) {
        return t.is_public(primary) == public_modifier && t.value_parameters(primary).is_empty();
    }
    let secondary = t.secondary_constructors(class);
    secondary.is_empty() || secondary.iter().any(|c| t.is_public(*c) == public_modifier && t.value_parameters(*c).is_empty())
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UtilityClassWithPublicConstructorSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    const VIOLATIONS: &str = r#"
        class UtilityClassWithDefaultConstructor { // violation
            companion object {
                val C = 0
            }
        }

        class UtilityClassWithPrimaryConstructor1 constructor() { // violation
            companion object {
                val C = 0
            }
        }

        class UtilityClassWithPrimaryConstructor2() { // violation
            companion object {
                val C = 0
            }
        }

        @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
        class UtilityClassWithSecondaryConstructor { // violation
            constructor()

            companion object {
                val C = 0
            }
        }

        class UtilityClassWithEmptyCompanionObj { // violation
            companion object
        }

        @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
        open class OpenUtilityClass { // violation - utility class should be final
            internal constructor()

            companion object {
                val C = 0
            }
        }

        sealed class SealedParent {
            companion object {
                fun create(foo: Int?, bar: String?): SealedParent? =
                    when {
                        foo != null -> FooChild(foo)
                        bar != null -> BarChild(bar)
                        else -> null
                    }
            }
        }

        data class FooChild(val foo: Int) : SealedParent()
        data class BarChild(val bar: String) : SealedParent()
    "#;

    #[test]
    fn reports_utility_classes_with_a_public_constructor() {
        assert_eq!(lint(super::provider(), &trim_indent(VIOLATIONS)).len(), 6);
    }

    #[test]
    fn reports_utility_classes_which_are_marked_as_open() {
        let findings = lint(super::provider(), &trim_indent(VIOLATIONS));
        let count = findings.iter().filter(|f| f.finding.message.contains("The utility class OpenUtilityClass should be final.")).count();
        assert_eq!(count, 1);
    }

    #[test]
    fn does_not_report_given_classes() {
        let code = trim_indent(
            r#"
            class UtilityClassWithPrimaryPrivateConstructorOk private constructor() {
                companion object {
                    val C = 0
                }
            }

            class UtilityClassWithPrimaryInternalConstructorOk internal constructor() {
                companion object {
                    val C = 0
                }
            }

            @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
            class UtilityClassWithSecondaryConstructorOk {
                private constructor()

                companion object {
                    val C = 0
                }
            }

            @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
            class NoUtilityClassBecauseOfInterface : InterfaceWithCompanionObject {
                constructor()

                companion object {
                    val C = 0
                }
            }

            open class UtilityClassesNegativeParent(val i: Int)
            @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
            class NoUtilityClassBecauseOfInheritance : UtilityClassesNegativeParent {
                constructor(i: Int) : super(i)

                companion object {
                    val C = 0
                }
            }

            class NoUtilityClasses {
                private val i = 0

                class EmptyClass1 {}
                class EmptyClass2

                @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
                class ClassWithSecondaryConstructor {
                    constructor()
                }

                class ClassWithInstanceFunc {

                    fun f() {}

                    companion object {
                        val C = 0
                    }
                }

                class ClassWithPrimaryConstructorParameter1(val i: Int) {

                    companion object {
                        val C = 0
                    }
                }

                class ClassWithPrimaryConstructorParameter2 constructor(val i: Int) {

                    companion object {
                        val C = 0
                    }
                }

                @Suppress("ConvertSecondaryConstructorToPrimary", "RedundantSuppression")
                class ClassWithSecondaryConstructorParameter {

                    constructor(i: Int)

                    companion object {
                        val C = 0
                    }
                }

                companion object {
                    val C = 0
                }
            }

            interface InterfaceWithCompanionObject {
                companion object {
                    val C = 0
                }
            }

            interface SomeInterface
            class SomeImplementation : SomeInterface
            class NotUtilityClass : SomeInterface by SomeImplementation() {
                // Issue#682 - Class with delegate is no utility class
                companion object {
                    val C = 0
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_get_triggered_for_utility_class() {
        let code = trim_indent(
            r#"
            @Retention(AnnotationRetention.SOURCE)
            @StringDef(
                Gender.MALE,
                Gender.FEMALE
            )
            annotation class Gender {
                companion object {
                    const val MALE = "male"
                    const val FEMALE = "female"
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
