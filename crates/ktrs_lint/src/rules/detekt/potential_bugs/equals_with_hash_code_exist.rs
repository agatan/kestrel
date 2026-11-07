//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/EqualsWithHashCodeExist.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util::{report_at_name, CLASS_OR_OBJECT};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EqualsWithHashCodeExist",
            rule_set: "potential-bugs",
            description: "Always override hashCode when you override equals. \
                All hash-based collections depend on objects meeting the equals-contract. \
                Two equal objects must produce the same hashcode. When inheriting equals or hashcode, \
                override the inherited and call the super method for clarification.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(EqualsWithHashCodeExist { meta: meta.clone() }),
    }
}

struct EqualsWithHashCodeExist {
    meta: RuleMeta,
}

impl Rule for EqualsWithHashCodeExist {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // detekt's visitor neither descends into named functions nor into data classes, so
        // functions below either are never seen. Every other equals/hashCode function marks the
        // innermost enclosing class or object.
        let mut owners: Vec<(NodeId, bool, bool)> = Vec::new();
        for &f in ctx.nodes(FUN) {
            let is_equals = t.is_equals_function(f);
            let is_hash_code = t.is_hash_code_function(f);
            if !(is_equals || is_hash_code) || t.is_top_level(f) {
                continue;
            }
            let mut owner = None;
            let mut visited = true;
            for a in t.ancestors(f) {
                let kind = t.kind(a);
                if kind == FUN || (kind == CLASS && t.is_data(a)) {
                    visited = false;
                    break;
                }
                if owner.is_none() && CLASS_OR_OBJECT.contains(&kind) {
                    owner = Some(a);
                }
            }
            // Without an enclosing class (a local function), detekt's queue would be empty; the
            // ancestor check above already excludes those.
            let Some(owner) = owner.filter(|_| visited) else { continue };
            match owners.iter_mut().find(|o| o.0 == owner) {
                Some(o) => {
                    o.1 |= is_equals;
                    o.2 |= is_hash_code;
                }
                None => owners.push((owner, is_equals, is_hash_code)),
            }
        }
        for (owner, equals, hash_code) in owners {
            if equals != hash_code {
                report_at_name(ctx, owner, "A class should always override hashCode when overriding equals and the other way around.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/EqualsWithHashCodeExistSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_hash_code_without_equals_function() {
        let code = r#"
                class A {
                    override fun hashCode(): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_equals_without_hash_code_function() {
        let code = r#"
                class A {
                    override fun equals(other: Any?): Boolean { return super.equals(other) }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_a_different_equals_function_signature() {
        let code = r#"
                class A {
                    fun equals(other: Any?, i: Int): Boolean { return super.equals(other) }
                    override fun hashCode(): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_a_different_hashcode_function_signature() {
        let code = r#"
                class A {
                    override fun equals(other: Any?): Boolean { return super.equals(other) }
                    fun hashCode(i: Int): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_a_different_overridden_equals_function_signature() {
        let code = r#"
                interface I {
                    fun equals(other: Any?, i: Int): Boolean
                }

                class A : I {
                    override fun equals(other: Any?, i: Int): Boolean { return super.equals(other) }
                    override fun hashCode(): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_a_different_overridden_hash_code_function_signature() {
        let code = r#"
                interface I {
                    fun hashCode(i: Int): Int
                }

                class A : I {
                    override fun equals(other: Any?): Boolean { return super.equals(other) }
                    override fun hashCode(i: Int): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_equals_with_hash_code_function() {
        let code = r#"
                class A {
                    override fun equals(other: Any?): Boolean { return super.equals(other) }
                    override fun hashCode(): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_using_nullable_any() {
        let code = r#"
                class A {
                    override fun equals(other: kotlin.Any?): Boolean { return super.equals(other) }
                    override fun hashCode(): Int { return super.hashCode() }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn doesnt_report_when_custom_method_named_equals_with_extension_receiver_is_used_6569() {
        let code = r#"
                open class Base1 {
                    open fun Base1.equals(other: Any?): Boolean {
                        return false
                    }
                }
                class A1 : Base1() {
                    override fun Base1.equals(other: Any?): Boolean {
                        return true
                    }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn doesnt_report_when_custom_method_named_hash_code_with_extension_receiver_is_used_6569() {
        let code = r#"
                open class Base1 {
                    open fun Base1.hashCode(): Int {
                        return 0
                    }
                }
                class A1 : Base1() {
                    override fun Base1.hashCode(): Int {
                        return 1
                    }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_equals_or_hashcode_violation_on_data_class() {
        let code = r#"
                data class EqualsData(val i: Int) {
                    override fun equals(other: Any?): Boolean {
                        return super.equals(other)
                    }
                }
        "#;
        assert_eq!(findings(code), 0);
    }
}
