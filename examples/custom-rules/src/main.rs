//! Example: a project-specific `ktrs` binary with a custom rule set.
//!
//! Rules are configured in detekt.yml under their rule set id, exactly like built-in rules:
//!
//! ```yaml
//! custom:
//!   ForbiddenCall:
//!     active: true
//!     functions: ['println', 'kotlin.io.println']
//! ```

use ktrs_lint::{Config, FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;

/// Reports calls to configured functions by (possibly qualified) callee text.
///
/// This is a syntax-level rule; type-aware rules use the semantic API once a file has been
/// resolved (see docs/EXTENSIBILITY.md).
struct ForbiddenCall {
    meta: RuleMeta,
    functions: Vec<String>,
}

impl Rule for ForbiddenCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(callee) = tree.child_nodes(call).next() else { continue };
            if tree.kind(callee) != REFERENCE_EXPRESSION {
                continue;
            }
            let name = tree.node_text(callee);
            // Qualified form `a.b.f(...)`: the call is the selector of a DOT_QUALIFIED_EXPRESSION.
            let qualified = tree
                .parent(call)
                .filter(|p| tree.kind(*p) == DOT_QUALIFIED_EXPRESSION)
                .map(|p| {
                    let t = tree.node_text(p);
                    t[..t.len() - tree.node_text(call).len()].to_owned() + name
                });
            let hit = self.functions.iter().any(|f| f == name || qualified.as_deref() == Some(f.as_str()));
            if hit {
                ctx.report(call, format!("Call to `{name}` is forbidden in this project."));
            }
        }
    }
}

fn providers() -> Vec<RuleProvider> {
    vec![RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenCall",
            rule_set: "custom",
            description: "Reports calls to forbidden functions.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta: &RuleMeta, config: &Config| {
            Box::new(ForbiddenCall { meta: meta.clone(), functions: config.str_list_or("functions", &[]) })
        },
    }]
}

fn main() -> std::process::ExitCode {
    ktrs::run(std::env::args().skip(1).collect(), &[providers])
}
