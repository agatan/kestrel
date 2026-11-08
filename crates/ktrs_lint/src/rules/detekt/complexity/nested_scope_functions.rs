//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/NestedScopeFunctions.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::typed_util::*;
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NestedScopeFunctions",
            rule_set: "complexity",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(NestedScopeFunctions {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct NestedScopeFunctions {
    meta: RuleMeta,
    config: Config,
}
impl Rule for NestedScopeFunctions {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let max = config.int_or("allowedDepth", 1);
        let patterns: Vec<_> = config
            .str_list_or(
                "functions",
                &[
                    "kotlin.apply",
                    "kotlin.run",
                    "kotlin.with",
                    "kotlin.let",
                    "kotlin.also",
                ],
            )
            .iter()
            .map(|s| {
                FunctionMatcher::from_signature(s).unwrap_or_else(|| {
                    crate::rules::detekt::common::invalid_config(
                        &self.meta,
                        "functions",
                        format!("invalid function signature: {s}"),
                    )
                })
            })
            .collect();
        let is_scope = |n| {
            sem.call(n).is_some_and(|c| {
                std::iter::once(c.symbol())
                    .chain(c.symbol().all_overridden())
                    .any(|s| patterns.iter().any(|p| p.matches(sem, s)))
            })
        };
        for f in super::outermost_functions(ctx) {
            for call in t
                .descendants(f)
                .filter(|n| t.kind(*n) == CALL_EXPRESSION && is_scope(*n))
            {
                let mut depth = 1;
                let mut p = t.parent(call);
                while let Some(n) = p {
                    if n == f {
                        break;
                    }
                    if t.kind(n) == CALL_EXPRESSION && is_scope(n) {
                        depth += 1
                    }
                    p = t.parent(n);
                }
                if depth > max {
                    let name = t
                        .callee_expression(call)
                        .map(|n| t.node_text(n))
                        .unwrap_or("null");
                    ctx.report(call,format!("The scope function '{name}' is nested too deeply ('{depth}'). The maximum allowed depth is set to '{max}'."));
                }
            }
        }
    }
}

const DESCRIPTION: &str =
    "Over-using scope functions makes code confusing, hard to read and bug prone.";

// Port of upstream NestedScopeFunctionsSpec.kt.
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        should_report_nesting,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run {
                    1.run { }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_mixed_nesting,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run {
                    with(1) { }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_when_valid_scope_in_between,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run {
                    "valid".apply {
                        with(1) { }
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_not_report_in_nested_function,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run { }
                fun f2() {
                    with(1) { }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_not_report_in_neighboring_scope_functions,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run { }
                1.run { }
                with(1) {}
                with(1) {}
            }
        "###,
        0
    );
    typed_case!(
        should_not_report_scope_functions_that_have_exactly_the_allowed_depth,
        "allowedDepth: 1\nfunctions: ['kotlin.run', 'kotlin.with']",
        r###"
            fun f() {
                1.run {
                }
            }
        "###,
        0
    );
}
