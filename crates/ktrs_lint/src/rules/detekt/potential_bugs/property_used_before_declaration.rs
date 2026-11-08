//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/PropertyUsedBeforeDeclaration.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PropertyUsedBeforeDeclaration",
            rule_set: "potential-bugs",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(PropertyUsedBeforeDeclaration {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct PropertyUsedBeforeDeclaration {
    meta: RuleMeta,
    config: Config,
}
impl Rule for PropertyUsedBeforeDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let _ = config;
        for &class in ctx.nodes(CLASS).iter().chain(ctx.nodes(OBJECT_DECLARATION)) {
            let Some(body) = t.first_child_of_kind(class, CLASS_BODY) else {
                continue;
            };
            let members: Vec<_> = t
                .children(body)
                .filter(|n| !matches!(t.kind(*n), CLASS | OBJECT_DECLARATION))
                .collect();
            let properties: std::collections::HashSet<_> = members
                .iter()
                .filter(|n| t.kind(**n) == PROPERTY)
                .filter_map(|n| sem.declaration(*n))
                .map(|s| s.handle)
                .collect();
            let mut declared = std::collections::HashSet::new();
            let mut reported = std::collections::HashSet::new();
            for member in members {
                let mut roots = vec![member];
                let initializer = if t.kind(member) == PROPERTY {
                    t.initializer(member)
                } else if t.kind(member) == CLASS_INITIALIZER {
                    t.first_child_of_kind(member, BLOCK)
                } else {
                    None
                };
                let mut calls = initializer.into_iter().collect::<Vec<_>>();
                let mut visited = std::collections::HashSet::new();
                while let Some(root) = calls.pop() {
                    for call in t.descendants(root).filter(|n| {
                        t.kind(*n) == CALL_EXPRESSION
                            && !t
                                .ancestors(*n)
                                .take_while(|n| *n != root)
                                .any(|n| matches!(t.kind(n), FUN | CLASS | OBJECT_DECLARATION))
                    }) {
                        let Some(f) = sem
                            .call(call)
                            .map(|c| c.symbol())
                            .filter(|s| s.info().visibility == ktrs_semantic::Visibility::Private)
                            .and_then(|s| s.declaration_node())
                        else {
                            continue;
                        };
                        if t.parent(f) == Some(body) && visited.insert(f) {
                            roots.push(f);
                            calls.push(f)
                        }
                    }
                }
                for root in roots {
                    for r in t.descendants(root).filter(|n| {
                        t.kind(*n) == REFERENCE_EXPRESSION
                            && (root == member
                                || !t
                                    .ancestors(*n)
                                    .take_while(|n| *n != root)
                                    .any(|n| matches!(t.kind(n), FUN | CLASS | OBJECT_DECLARATION)))
                    }) {
                        let Some(s) = sem.reference(r) else { continue };
                        if properties.contains(&s.handle)
                            && !declared.contains(&s.handle)
                            && reported.insert(r)
                        {
                            ctx.report(
                                r,
                                format!("'{}' is used before declaration.", t.node_text(r)),
                            );
                        }
                    }
                }
                if t.kind(member) == PROPERTY {
                    if let Some(s) = sem.declaration(member) {
                        declared.insert(s.handle);
                    }
                }
            }
        }
    }
}

const DESCRIPTION: &str = "Properties before declaration should not be used.";

// Ported from upstream PropertyUsedBeforeDeclarationSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{trim_indent, lint_typed_files};
    use crate::typed_case;
    typed_case!(
        used_before_declaration_in_getter,
        "",
        r##"
            class C {
                private val number get() = if (isValid) 1 else 0
                val list = listOf(number)
                private val isValid = true
            }
            fun main() {
                println(C().list) // [0]
            }
        "##,
        1
    );
    typed_case!(
        used_before_declaration_in_init,
        "",
        r##"
            class C {
                init {
                    run {
                        println(isValid) // false
                    }
                }
                private val isValid = true
            }
            fun main() {
                C()
            }
        "##,
        1
    );
    typed_case!(
        used_before_declaration_in_function,
        "",
        r##"
            class C {
                fun f() = isValid
                private val isValid = true
            }
        "##,
        1
    );
    typed_case!(
        used_before_declaration_through_private_function_called_in_init,
        "",
        r##"
            class C {
                init {
                    setup()
                }
                private val isValid = true
                private fun setup() {
                    println(isValid)
                }
            }
            fun main() {
                C()
            }
        "##,
        1
    );
    typed_case!(
        used_before_declaration_through_private_function_called_in_property_initializer,
        "",
        r##"
            class C {
                val list = listOf(number())
                private val isValid = true
                private fun number() = if (isValid) 1 else 0
            }
            fun main() {
                println(C().list) // [0]
            }
        "##,
        1
    );
    typed_case!(
        used_before_declaration_through_nested_private_function_calls_from_init,
        "",
        r##"
            class C {
                init {
                    setup()
                }
                private val isValid = true
                private fun setup() {
                    number()
                }
                private fun number() = if (isValid) 1 else 0
            }
            fun main() {
                C()
            }
        "##,
        1
    );
    typed_case!(
        used_after_declaration_in_getter,
        "",
        r##"
            class C {
                private val isValid = true
                private val number get() = if (isValid) 1 else 0
                val list = listOf(number)
            }
        "##,
        0
    );
    typed_case!(
        used_after_declaration_through_private_function_called_in_init,
        "",
        r##"
            class C {
                private val isValid = true
                init {
                    setup()
                }
                private fun setup() {
                    println(isValid) // true
                }
            }
        "##,
        0
    );
    typed_case!(
        does_not_duplicate_direct_and_indirect_reports,
        "",
        r##"
            class C {
                init {
                    setup()
                }
                private fun setup() {
                    println(isValid) // false
                }
                private val isValid = true
            }
        "##,
        1
    );
    typed_case!(
        variable_shadowing,
        "",
        r##"
            class C {
                fun f(): Boolean  {
                    val isValid = true 
                    return isValid
                }
                private val isValid = true
            }
        "##,
        0
    );
    typed_case!(
        used_before_declaration_in_nested_object,
        "",
        r##"
            object Outer {
                object O {
                    val inner = outer1
                }
            
                class C {
                    val inner = outer2
                }
            
                annotation class Ann(val value: String)
                interface I {
                    fun f(@Ann(outer3) namedProp: String)
                }
            
                val outer1 = "value1"
                val outer2 = "value2"
                const val outer3 = "value3"
            }
        "##,
        0
    );
    typed_case!(
        used_before_declaration_in_inner_class,
        "",
        r##"
            class A {
                inner class B {
                    val inner = outer
                }
                val outer = "value"
            }
        "##,
        0
    );
    #[test]
    fn imported_function_is_used_9147() {
        let code = trim_indent(
            r##"
            import com.xyz.AccountCapabilities
            import com.xyz.accountCapabilities // this is a function

            class Demo {
               var accountCapabilities: AccountCapabilities? = accountCapabilities()
            }
        "##,
        );
        let extra = trim_indent(
            r##"
            package com.xyz
            
            class AccountCapabilities
            
            fun accountCapabilities() = AccountCapabilities()
        "##,
        );
        let issues = lint_typed_files(super::provider(), "", &code, &[&extra]).expect("stdlib");
        assert_eq!(issues.len(), 0);
    }
}
