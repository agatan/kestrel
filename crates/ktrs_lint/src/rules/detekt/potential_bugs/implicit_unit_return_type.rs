//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/ImplicitUnitReturnType.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ImplicitUnitReturnType",
            rule_set: "potential-bugs",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(ImplicitUnitReturnType {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct ImplicitUnitReturnType {
    meta: RuleMeta,
    config: Config,
}
impl Rule for ImplicitUnitReturnType {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let explicit = config.bool_or("allowExplicitReturnType", true);
        for &f in ctx.nodes(FUN) {
            if t.is_local(f) || (explicit && t.type_reference(f).is_some()) {
                continue;
            }
            let Some(sym) = sem.declaration(f) else {
                continue;
            };
            if !std::iter::once(f)
                .chain(
                    t.ancestors(f)
                        .filter(|n| matches!(t.kind(*n), CLASS | OBJECT_DECLARATION)),
                )
                .all(|n| {
                    sem.declaration(n).is_some_and(|s| {
                        matches!(
                            s.info().visibility,
                            ktrs_semantic::Visibility::Public
                                | ktrs_semantic::Visibility::Protected
                        )
                    })
                })
            {
                continue;
            }
            let Some(body) = t.body_expression(f) else {
                continue;
            };
            if t.kind(body) == BLOCK
                || t.node_text(body) == "Unit"
                || !sym.return_type().is_some_and(|ty| ty.is_unit())
            {
                continue;
            }
            let name = t.name(f).unwrap_or("null");
            let extra = if explicit {
                " or specify the return type explicitly"
            } else {
                ""
            };
            let target = t.name_identifier(f).unwrap_or(f);
            ctx.report(target,format!("'{name}' has the implicit return type `Unit`. Prefer using a block statement{extra}."));
        }
    }
}

const DESCRIPTION: &str = "Functions using expression statements have an implicit return type. Changing the type of the expression accidentally, changes the function return type. This may lead to backward incompatibility. Use a block statement to make clear this function will never return a value.";

// Ported from upstream ImplicitUnitReturnTypeSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        reports_implicit_unit_return_types,
        "",
        r##"
            fun errorProneUnit() = println("Hello Unit")
            fun errorProneUnitWithParam(param: String) = param.run { println(this) }
            fun String.errorProneUnitWithReceiver() = run { println(this) }
        "##,
        3
    );
    typed_case!(
        does_not_report_explicit_unit_return_type_by_default,
        "",
        r##"fun safeUnitReturn(): Unit = println("Hello Unit")"##,
        0
    );
    typed_case!(
        reports_explicit_unit_return_type_if_configured,
        "allowExplicitReturnType: false",
        r##"fun safeButStillReported(): Unit = println("Hello Unit")"##,
        1
    );
    typed_case!(
        does_not_report_for_block_statements,
        "",
        r##"
            fun blockUnitReturn() {
                println("Hello Unit")
            }
        "##,
        0
    );
    typed_case!(
        does_not_report_for_unit_expression,
        "",
        r##"
            fun foo() = Unit
        "##,
        0
    );
    typed_case!(
        does_not_report_non_public_functions,
        "",
        r##"
            private fun privateUnit() = println("Hello Unit")
            internal fun internalUnit() = println("Hello Unit")
        "##,
        0
    );
    typed_case!(
        reports_protected_functions,
        "",
        r##"
            open class C {
                protected fun protectedUnit() = println("Hello Unit")
            }
        "##,
        1
    );
    typed_case!(
        does_not_report_local_functions,
        "",
        r##"
            fun outer() {
                fun localUnit() = println("Hello Unit")
            }
        "##,
        0
    );
    typed_case!(
        reports_public_overrides,
        "",
        r##"
            open class Base {
                open fun base(): Unit = println("Hello Unit")
            }
            class Derived : Base() {
                override fun base() = println("Hello Unit")
            }
        "##,
        1
    );
    typed_case!(
        does_not_report_public_members_of_private_classes,
        "",
        r##"
            private class Hidden {
                fun publicButHidden() = println("Hello Unit")
            }
        "##,
        0
    );
}
