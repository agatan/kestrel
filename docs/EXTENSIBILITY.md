# Custom rules

Most project rules need no Rust: declare them in `ktrs-rules.yml` as Kotlin code patterns with
type predicates (resolved callee, receiver/argument/expression types, annotations), or write
them in JavaScript/TypeScript with an ESLint-like visitor API run by the embedded engine; see
[CUSTOM_RULES.md](CUSTOM_RULES.md). The Rust API below is for rule sets compiled into a
project-specific binary.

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

## Type-aware rules

Rules with `requires_types: true` get the resolved semantic model of the file through
`ctx.semantic()` (crate `ktrs_semantic`, re-exported as `ktrs_lint::semantic`). The model is
computed by the ktrs resolver (the Rust port of the Kotlin K2 frontend) and is addressed by CST
node, like the Analysis API's `analyze(element) { ... }` in detekt:

| Need | API | Analysis API equivalent |
|---|---|---|
| Resolved call: callee, receivers, argument mapping, type arguments, implicit receiver | `sem.call(node) -> Option<Call>` | `resolveToCall()?.successfulCallOrNull()` |
| Target of a name / `this` | `sem.reference(node)`, `sem.this_owner(node)` | `mainReference.resolveToSymbol()` |
| Declared symbol | `sem.declaration(node)` | `declaration.symbol` |
| Expression type (after smart casts) | `sem.expression_type(node) -> Option<Type>` | `expressionType` |
| Type of a type reference | `sem.type_reference(node)` | `typeReference.type` |
| Smart cast | `sem.smart_cast(node)` | `smartCastInfo` |
| Compiler diagnostics on an element | `sem.diagnostics_on(node)` | `directDiagnostics(...)` |
| Class by FQ name | `sem.class_type("java.time.Clock")` | `buildClassType(ClassId(...))` |

`Symbol::info()` gives the kind, `fq_name` (`java.time.LocalDate.now`), `id`
(`java/time/LocalDate.now`, the `CallableId`/`ClassId` form), containing class, origin (source,
Kotlin library, Java library, built-ins, synthetic, compiler plugin), visibility, modality,
modifiers and `is_extension`. Symbols also expose value parameters (names, types, defaults),
return/receiver types, type parameters, annotations with constant arguments, directly and
transitively overridden members, supertypes and declared members. `Type` offers the FQ class
name, nullability (`is_marked_nullable`, `can_be_null`, `is_flexible` for platform types),
arguments, rendering, and subtyping: `is_subtype_of("kotlin.collections.List")` (class-based)
and `is_subtype_of_type(other)` (full subtyping).

Type-aware rules run only with type resolution, like detekt's `RequiresAnalysisApi` rules in
`--analysis-mode full`: `ktrs check` lints every detekt Gradle task of the exported model that
has a classpath (`detektMain`, ...) with type resolution. The compilations of the task's sources
are resolved once with the `check` pipeline and files are linted in parallel with their models. Plain `detekt` tasks (no classpath)
skip these rules and do not resolve anything. Files whose compilation could not be exported
completely by Gradle are linted without them (with a warning), as `ktrs check` skips their
diagnostics.

Example (`examples/custom-rules`, `NowWithoutClock`): forbid `java.time.LocalDate.now()` and
friends without a `Clock`, by the resolved callee and overload, so aliases (`import
java.time.LocalDate as Day`), fully qualified calls and unrelated functions named `now` are
handled correctly:

```rust
fn check(&self, ctx: &mut FileContext<'_>) {
    let Some(sem) = ctx.semantic() else { return };
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(resolved) = sem.call(call) else { continue };
        let callee = resolved.symbol().info();
        let is_time_now = callee.name == "now"
            && callee.containing_class.as_deref().is_some_and(|c| CLOCK_AWARE_TYPES.contains(&c));
        if !is_time_now {
            continue;
        }
        let takes_clock = resolved.symbol().value_parameters().iter()
            .any(|p| sem.ty(p.ty).is_subtype_of("java.time.Clock"));
        if !takes_clock {
            ctx.report(call, format!("`{}()` reads the system clock; pass a `java.time.Clock`.", callee.fq_name));
        }
    }
}
```

The example's test shows how to resolve a snippet against the stdlib and the JDK
(`ktrs_resolve::harness`) and lint it with `Engine::with_type_resolution` and
`ktrs_resolve::semantic::FileSemantic`.
