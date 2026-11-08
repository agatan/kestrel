//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/MissingSuperCall.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MissingSuperCall",
            rule_set: "potential-bugs",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(MissingSuperCall {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct MissingSuperCall {
    meta: RuleMeta,
    config: Config,
}
impl Rule for MissingSuperCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let annotations = config.str_list_or(
            "mustInvokeSuperAnnotations",
            &[
                "androidx.annotation.CallSuper",
                "javax.annotation.OverridingMethodsMustInvokeSuper",
            ],
        );
        for &f in ctx.nodes(FUN) {
            if !t.is_override(f) {
                continue;
            }
            let Some(sym) = sem.declaration(f) else {
                continue;
            };
            let Some(parent) = sym.all_overridden().into_iter().find(|s| {
                s.annotations()
                    .iter()
                    .any(|a| annotations.contains(&a.fq_name))
            }) else {
                continue;
            };
            let id = parent.info().id;
            let found = t
                .descendants(f)
                .filter(|n| {
                    matches!(
                        t.kind(*n),
                        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
                    )
                })
                .any(|e| {
                    sem.call(e).is_some_and(|c| {
                        std::iter::once(c.symbol())
                            .chain(c.symbol().all_overridden())
                            .any(|s| s.info().id == id)
                    })
                });
            if !found {
                ctx.report(f, DESCRIPTION)
            }
        }
    }
}

const DESCRIPTION: &str = "Overriding method is missing a call to overridden super method.";

// Ported from upstream MissingSuperCallSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        super_method_has_callsuper_annotation,
        "",
        r##"
            package androidx.annotation
        
            annotation class CallSuper
            
            open class ParentClass {
                @CallSuper
                open fun someMethod(arg: Int) {
                }
            }
            
            class MyClass : ParentClass() {
                override fun someMethod(arg: Int) {
                }
            }
        "##,
        1
    );
    typed_case!(
        super_method_has_overridingmethodsmustinvokesuper_annotation,
        "",
        r##"
            package javax.annotation
        
            annotation class OverridingMethodsMustInvokeSuper
            
            open class ParentClass {
                @OverridingMethodsMustInvokeSuper
                open fun someMethod(arg: Int) {
                }
            }
            
            class MyClass : ParentClass() {
                override fun someMethod(arg: Int) {
                }
            }
        "##,
        1
    );
    typed_case!(
        super_method_has_user_defined_annotation,
        "mustInvokeSuperAnnotations: [\"p.Ann\"]",
        r##"
            package p
            annotation class Ann
            open class Foo {
                open fun x() {}
            }
            open class Bar: Foo() {
                @Ann
                override fun x() {
                    super.x()
                    println("Bar")
                }
            }
            class Baz: Bar() {
                override fun x() {
                    println("Baz")
                }
            }
        "##,
        1
    );
    typed_case!(
        super_super_methods_has_the_annotation,
        "mustInvokeSuperAnnotations: [\"Ann\"]",
        r##"
            annotation class Ann
            open class Foo {
                @Ann
                open fun x() {}
            }
            open class Bar: Foo() {
                override fun x() {
                    super.x()
                    println("Bar")
                }
            }
            class Baz: Bar() {
                override fun x() {
                    println("Baz")
                }
            }
        "##,
        1
    );
    typed_case!(
        super_super_methods_has_the_annotation_2,
        "mustInvokeSuperAnnotations: [\"Ann\"]",
        r##"
            annotation class Ann
            open class Foo {
                @Ann
                open fun x() {}
            }
            open class Bar: Foo() {
                override fun x() {
                    super.x()
                    println("Bar")
                }
            }
            class Baz: Bar() {
                override fun x() {
                    super.x()
                    println("Baz")
                }
            }
        "##,
        0
    );
    typed_case!(
        super_methods_has_no_annotation,
        "mustInvokeSuperAnnotations: [\"Ann\"]",
        r##"
            annotation class Ann
            open class Foo {
                open fun x() {}
            }
            class Bar: Foo() {
                override fun x() {
                    println("Bar")
                }
            }
        "##,
        0
    );
    typed_case!(
        overriding_method_calls_super_method,
        "mustInvokeSuperAnnotations: [\"foo.Bar\"]",
        r##"
            package foo
        
            annotation class Bar
            
            open class ParentClass {
                @Bar
                open fun someMethod(arg: Int) {
                }
                @Bar
                open fun someMethod(b: Boolean) {
                }
            }
            
            class MyClass : ParentClass() {
                override fun someMethod(arg: Int) {
                    super.someMethod(arg)
                    println()
                }
                override fun someMethod(b: Boolean) {
                    if (b) {
                        super.someMethod(b)
                    }
                    println()
                }
            }
        "##,
        0
    );
    typed_case!(
        overriding_method_calls_super_method_with_explicit_type,
        "mustInvokeSuperAnnotations: [\"Ann\"]",
        r##"
            annotation class Ann
            interface A {
                @Ann
                fun f() {}
            }
            interface B {
                fun f() {}
            }
            class X : A, B {
                override fun f() {
                    super<A>.f()
                }
            }
        "##,
        0
    );
    typed_case!(
        overriding_method_calls_another_super_method,
        "mustInvokeSuperAnnotations: [\"Ann\"]",
        r##"
            annotation class Ann
            open class Foo {
                @Ann
                open fun x() {}
                fun y() {}
            }
            class Bar: Foo() {
                override fun x() {
                    super.y()
                }
            }
        "##,
        1
    );
}
