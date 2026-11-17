//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnsafeCallOnNullableType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

pub fn provider() -> crate::rule::RuleProvider {
    crate::rule::RuleProvider {
        meta: crate::rule::RuleMeta {
            id: "UnsafeCallOnNullableType",
            rule_set: "potential-bugs",
            description: "Unsafe calls on nullable types detected. These calls will throw a NullPointerException in case the nullable value is null.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| Box::new(UnsafeCallOnNullableType { meta: meta.clone(), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct UnsafeCallOnNullableType {
    meta: crate::rule::RuleMeta,
    /// detekt 1.23.8: `baseExpression?.getType(bindingContext)?.nullability() == NULLABLE`. K1's
    /// recorded type is the one before a smart cast, and `nullability()` (`TypeUtils.isNullableType`,
    /// not for platform types) also holds for a type parameter with a nullable bound.
    detekt1: bool,
}

impl crate::rule::Rule for UnsafeCallOnNullableType {
    fn meta(&self) -> &crate::rule::RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut crate::rule::FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(POSTFIX_EXPRESSION) {
            if t.operation_token(e) != Some(EXCLEXCL) {
                continue;
            }
            let Some(base) = t.unary_base(e) else { continue };
            let nullable = if self.detekt1 {
                let ty = sem.smart_cast(base).map(|c| sem.ty(c.original_type)).or_else(|| sem.expression_type(base));
                ty.is_some_and(|ty| !ty.is_flexible() && ty.can_be_null())
            } else {
                sem.expression_type(base).is_some_and(|ty| ty.is_marked_nullable())
            };
            if nullable {
                ctx.report(e, "Calling !! on a nullable type will throw a NullPointerException at runtime in case the value is null. It should be avoided.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_unsafe_call_on_nullable_type, "", r#"fun test(str: String?) {
    println(str!!.length)
}"#, 1);
    typed_case!(does_not_report_unsafe_call_on_platform_type, "", r#"import java.util.UUID

val version = UUID.randomUUID()!!"#, 0);
    typed_case!(does_not_report_safe_call_on_nullable_type, "", r#"fun test(str: String?) {
    println(str?.length)
}"#, 0);
    typed_case!(does_not_report_safe_call_in_combination_with_the_elvis_operator, "", r#"fun test(str: String?) {
    println(str?.length ?: 0)
}"#, 0);

    /// Positions detekt-cli 1.23.8 reports (Kotlin 2.0.21 stdlib): also after a smart cast and
    /// on type parameters with a nullable bound; not on platform types, `T : Any` or `T & Any`.
    #[test]
    fn detekt1_uses_the_declared_type_and_k1_nullability() {
        let code = r#"fun f(x: String?) {
    if (x != null) println(x!!.length)
}

fun <T> g(t: T) = t!!

fun <T : Any> h(t: T?) = t!!

fun <T : Any> k(t: T) = t!!

fun j(): String = System.getProperty("a")!!

fun <T> m(t: T & Any) = t!!

class C(var v: String?) {
    fun n() = if (v != null) v!!.length else 0
}

fun <T : CharSequence?> p(t: T) = t!!

fun q(m: Map<String, Int>) = m["a"]!!
"#;
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_1x(super::provider(), "", code) else { return };
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(2, 28), (5, 19), (7, 26), (16, 30), (19, 35), (21, 30)]);
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code).unwrap();
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(7, 26), (16, 30), (21, 30)]);
    }
}

