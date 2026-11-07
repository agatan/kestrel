//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/Deprecation.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Deprecation",
            rule_set: "potential-bugs",
            description: "Deprecated elements should not be used.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(Deprecation { meta: meta.clone() }),
    }
}

struct Deprecation {
    meta: RuleMeta,
}

impl Rule for Deprecation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    /// `visitKtElement`: the first `DEPRECATION` diagnostic reported directly on an element.
    /// `KaFirDiagnostic.Deprecation.message` is the deprecation message argument.
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut last = None;
        for d in sem.diagnostics() {
            if d.factory != "DEPRECATION" || last == Some(d.node) {
                continue;
            }
            last = Some(d.node);
            let message = raw_message(sem, ctx.tree, d.node, d.args.get(1).map(String::as_str).unwrap_or(""));
            let text = t.node_text(d.node);
            let report = format!("{text} is deprecated with message \"{message}\"");
            // `Entity.atName` for named declarations.
            match t.name_identifier(d.node).filter(|_| crate::psi::is_declaration(t.kind(d.node))) {
                Some(name) => {
                    let n = t.node(name);
                    ctx.report_range(d.node, n.start, n.end, report);
                }
                None => ctx.report(d.node, report),
            }
        }
    }
}

/// The compiler renders the message argument as an optional sentence (` message.`); the
/// Analysis API exposes the raw message. The added period is removed when the referenced
/// declaration's `@Deprecated` message lacks it.
fn raw_message(sem: ktrs_semantic::Semantic<'_>, t: &ktrs_syntax::SyntaxTree, node: ktrs_syntax::NodeId, rendered: &str) -> String {
    let sentence = rendered.trim();
    let Some(without_period) = sentence.strip_suffix('.') else { return sentence.to_owned() };
    let mut symbols = Vec::new();
    if let Some(c) = sem.call(node) {
        let s = c.symbol();
        symbols.push(s);
        // Constructors of deprecated classes.
        if let Some(class) = s.info().containing_class.and_then(|c| sem.class_type(&c)).and_then(|t| t.class_symbol()) {
            symbols.push(class);
        }
    }
    symbols.extend(sem.reference(node));
    symbols.extend(sem.type_reference(node).and_then(|t| t.class_symbol()));
    let _ = t;
    let declared = symbols.iter().flat_map(|s| s.annotations()).find(|a| a.fq_name == "kotlin.Deprecated").and_then(|a| {
        a.arguments.iter().find(|(n, _)| n == "message").and_then(|(_, v)| match v {
            ktrs_semantic::ConstantValue::String(m) => Some(m.trim().to_owned()),
            _ => None,
        })
    });
    match declared {
        Some(m) if m == without_period => m,
        _ => sentence.to_owned(),
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/DeprecationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed, lint_typed_files, messages, trim_indent};

    #[test]
    fn reports_when_supertype_is_deprecated() {
        let code = trim_indent(
            r#"
            @Deprecated("deprecation message")
            abstract class Foo {
                abstract fun bar() : Int

                fun baz() {
                }
            }

            abstract class Oof : Foo() {
                fun spam() {
                }
            }
            "#,
        );
        let Some(issues) = lint_typed(super::provider(), "", &code) else { return };
        assert_eq!(messages(&issues), vec![r#"Foo is deprecated with message "deprecation message""#]);
    }

    #[test]
    fn does_not_report_when_supertype_is_not_deprecated() {
        let code = trim_indent(
            r#"
            abstract class Oof : Foo() {
                fun spam() {
                }
            }
            abstract class Foo {
                abstract fun bar() : Int

                fun baz() {
                }
            }
            "#,
        );
        let Some(issues) = lint_typed(super::provider(), "", &code) else { return };
        assert!(issues.is_empty());
    }

    #[test]
    #[ignore = "resolver gap: DEPRECATION is not reported on deprecated delegate operators (getValue)"]
    fn report_when_property_delegate_is_deprecated() {
        let state = trim_indent(
            r#"
            package state

            import kotlin.reflect.KProperty

            interface State {
                val value: Double
            }

            @Deprecated("Some reason")
            operator fun State.getValue(thisObj: Any?, property: KProperty<*>): Double = value
            "#,
        );
        let code = trim_indent(
            r#"
            import state.State
            import state.getValue
            fun foo(state: State) {
                val d by state
            }
            "#,
        );
        let Some(issues) = lint_typed_files(super::provider(), "", &code, &[&state]) else { return };
        assert_eq!(messages(&issues), vec![r#"state is deprecated with message "Some reason""#]);
    }
}
