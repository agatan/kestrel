//! Example: a project-specific `ktrs` binary with a custom rule set.
//!
//! Rules are configured in detekt.yml under their rule set id, exactly like built-in rules:
//!
//! ```yaml
//! custom:
//!   ForbiddenCall:
//!     active: true
//!     functions: ['println', 'kotlin.io.println']
//!   NowWithoutClock:
//!     active: true
//! ```
//!
//! `NowWithoutClock` needs type resolution: it runs with `ktrs lint --model ... --task detektMain`
//! (detekt tasks with a classpath), like detekt's `RequiresAnalysisApi` rules.

use ktrs_lint::{Config, FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;

/// Reports calls to configured functions by (possibly qualified) callee text.
///
/// This is a syntax-level rule: it matches text, so it cannot tell `java.time.LocalDate.now()`
/// from a project function named `now`. See [`NowWithoutClock`] for the type-aware variant.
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

/// Type-aware: reports `now()` of `java.time` types called without a `java.time.Clock`, matching
/// by the resolved callee (whatever the import, alias or receiver spelling) and by the selected
/// overload's parameters.
struct NowWithoutClock {
    meta: RuleMeta,
}

const CLOCK_AWARE_TYPES: &[&str] =
    &["java.time.LocalDate", "java.time.LocalDateTime", "java.time.LocalTime", "java.time.Instant", "java.time.ZonedDateTime", "java.time.OffsetDateTime"];

impl Rule for NowWithoutClock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // Always present for `requires_types` rules.
        let Some(sem) = ctx.semantic() else { return };
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(resolved) = sem.call(call) else { continue };
            let callee = resolved.symbol().info();
            let is_time_now = callee.name == "now" && callee.containing_class.as_deref().is_some_and(|c| CLOCK_AWARE_TYPES.contains(&c));
            if !is_time_now {
                continue;
            }
            let takes_clock = resolved.symbol().value_parameters().iter().any(|p| sem.ty(p.ty).is_subtype_of("java.time.Clock"));
            if !takes_clock {
                ctx.report(call, format!("`{}()` reads the system clock; pass a `java.time.Clock`.", callee.fq_name));
            }
        }
    }
}

fn providers() -> Vec<RuleProvider> {
    vec![
        RuleProvider {
            meta: RuleMeta {
                id: "NowWithoutClock",
                rule_set: "custom",
                description: "java.time `now()` must receive a Clock.",
                active_by_default: false,
                requires_types: true,
                autocorrect: false,
            },
            create: |meta: &RuleMeta, _config: &Config| Box::new(NowWithoutClock { meta: meta.clone() }),
        },
        RuleProvider {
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
        },
    ]
}

fn main() -> std::process::ExitCode {
    ktrs::run(std::env::args().skip(1).collect(), &[providers])
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};

    /// Resolves `code` against the stdlib and the JDK and lints it with `NowWithoutClock`.
    fn lint(code: &str) -> Option<Vec<String>> {
        let classpath = vec![stdlib_jar()?, jdk_image()?];
        let module = MemoryModule { name: "main".into(), files: vec![("Test.kt".into(), code.into())], dependencies: vec![], friends: vec![], language: Default::default() };
        let project = build(&[module], &classpath).resolve_all();
        let config = ktrs_lint::Config::from_yaml_str("custom:\n  NowWithoutClock:\n    active: true\n").expect("config");
        let engine = ktrs_lint::Engine::with_type_resolution(&super::providers(), &config, Path::new("/")).expect("engine");
        let tree = &project.trees[0];
        let issues = ktrs_resolve::body::pipeline::with_big_stacks(|| {
            let semantic = ktrs_resolve::semantic::FileSemantic::new(project.phase, ktrs_sema::hir::FileId::new(0), tree, Vec::new());
            engine.lint_with_semantic("/Test.kt", tree, Some(&semantic))
        });
        Some(issues.into_iter().map(|i| format!("{}:{} {}", i.line, i.column, i.finding.message)).collect())
    }

    #[test]
    fn matches_the_resolved_callee_and_overload() {
        let code = "import java.time.Clock\nimport java.time.LocalDate\nimport java.time.LocalDate as Day\n\nobject Now { fun now() = 1 }\n\nfun f(clock: Clock) {\n    LocalDate.now()\n    Day.now()\n    java.time.Instant.now()\n    LocalDate.now(clock)\n    Now.now()\n}\n";
        let Some(issues) = lint(code) else { return };
        assert_eq!(
            issues,
            vec![
                "8:15 `java.time.LocalDate.now()` reads the system clock; pass a `java.time.Clock`.",
                "9:9 `java.time.LocalDate.now()` reads the system clock; pass a `java.time.Clock`.",
                "10:23 `java.time.Instant.now()` reads the system clock; pass a `java.time.Clock`.",
            ]
        );
    }
}
