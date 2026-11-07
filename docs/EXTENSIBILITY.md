# Custom rules

ktrs rules are Rust types implementing `ktrs_lint::Rule`. Built-in rule sets (detekt ports,
ktlint wrapper ports) and custom rule sets use the same API, configuration (`detekt.yml`
under the rule set id), `@Suppress` handling, path filters and reports.

## Adding a rule set to your project

Build a project-specific binary that links your rules into the CLI:

```rust
fn main() -> std::process::ExitCode {
    ktrs::run(std::env::args().skip(1).collect(), &[my_rules::providers])
}
```

`examples/custom-rules` is a complete example (`ForbiddenCall`). Compiling rules into the
binary keeps them as fast as built-in ones: they run in the same single pass over the
kind-indexed tree and in parallel over files.

## Rule API

- `RuleMeta`: id, rule set, default activation, whether it needs types.
- `Rule::check(&self, ctx: &mut FileContext)`: iterate nodes by kind with `ctx.nodes(KIND)`,
  navigate the PSI-shaped CST (`ktrs_syntax::nav`, typed accessors in `ktrs_syntax::ast`),
  and report with `ctx.report(node, message)`; the reported node decides `@Suppress`
  scoping, as in detekt.
- Configuration values come from `Config` (`str_list_or`, `int_or`, ...).

## Type-aware rules (in progress)

Rules with `requires_types: true` will receive the resolved semantic model of the file
(resolved calls with their target symbols, expression types, smart casts) from the ktrs
resolver, the Rust port of the Kotlin K2 frontend. This is what enables rules such as
"forbid `java.time.LocalDate.now()` without a clock" to match by resolved callee instead of
by text.
