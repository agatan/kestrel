# Custom rules

Project rules need no build: declare them in `.kestrel/rules.yml` as Kotlin code patterns with type
predicates (resolved callee, receiver/argument/expression types, annotations), or write them in
JavaScript/TypeScript with an ESLint-like visitor API run by the embedded engine; see
[CUSTOM_RULES.md](CUSTOM_RULES.md). Custom rules use the same configuration (`detekt.yml` under
the rule set id), `@Suppress` handling, path filters and reports as the built-in rule sets
(detekt ports, ktlint wrapper ports).

The former Rust implementation also offered compiled rule crates linked into a project-specific
binary (`kestrel_lint::Rule`, `examples/custom-rules`). The Go implementation has no such plugin
API: every rule the examples showed (`ForbiddenCall`, `NowWithoutClock`) is a YAML or script rule.

## Type-aware rules

Rules that need types (`requiresTypes: true` in a script, or a type predicate in a pattern rule)
get the resolved semantic model of the file. The model is computed by the kestrel resolver (the Go
port of the Kotlin K2 frontend, `internal/resolve/semantic`) and is addressed by CST node, like
the Analysis API's `analyze(element) { ... }` in detekt:

| Need | Script API (`ctx.semantic`) | Analysis API equivalent |
|---|---|---|
| Resolved call: callee, receivers, argument mapping, type arguments, implicit invoke | `call(node)` | `resolveToCall()?.successfulCallOrNull()` |
| Target of a name / `this` | `reference(node)` | `mainReference.resolveToSymbol()` |
| Declared symbol | `declaration(node)` | `declaration.symbol` |
| Expression type (after smart casts) or type of a type reference | `typeOf(node)` | `expressionType`, `typeReference.type` |
| Compiler diagnostics on an element | `diagnostics(node)` | `directDiagnostics(...)` |

Symbols give the kind, `fqName` (`java.time.LocalDate.now`), `id` (`java/time/LocalDate.now`,
the `CallableId`/`ClassId` form), containing class, origin (source, Kotlin library, Java library,
built-ins, synthetic, compiler plugin), visibility, modality, modifiers, `isExtension`,
annotations with constant arguments, value parameters, return type and overridden members.
Types give the FQ class name, nullability (`nullable`, `canBeNull`, `platform`), arguments,
rendering and `isSubtypeOf(fqName)`. The full API is in [CUSTOM_RULES.md](CUSTOM_RULES.md).

Type-aware rules run only with type resolution, like detekt's `RequiresAnalysisApi` rules in
`--analysis-mode full`: `kestrel check` lints every detekt Gradle task of the exported model that
has a classpath (`detektMain`, ...) with type resolution. The compilations of the task's sources
are resolved once with the `check` pipeline and files are linted in parallel with their models.
Plain `detekt` tasks (no classpath) and `kestrel lint` skip these rules and do not resolve anything.
Files whose compilation could not be exported completely by Gradle are linted without them (with
a warning), as `kestrel check` skips their diagnostics.

Example (`NowWithoutClock` of the former Rust example, as a script): forbid
`java.time.LocalDate.now()` and friends without a `Clock`, by the resolved callee and overload,
so aliases (`import java.time.LocalDate as Day`), fully qualified calls and unrelated functions
named `now` are handled correctly:

```js
const CLOCK_AWARE = ["java.time.LocalDate", "java.time.LocalDateTime", "java.time.Instant"];
export default {
  id: "NowWithoutClock",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || call.symbol.name !== "now" || !CLOCK_AWARE.includes(call.symbol.containingClass)) return;
      if (!call.symbol.parameters.some((p) => p.type.isSubtypeOf("java.time.Clock"))) {
        ctx.report(node, `${call.symbol.fqName}() reads the system clock; pass a java.time.Clock.`);
      }
    },
  },
};
```

## Built-in rules

Built-in rules are Go types implementing `lint.Rule` (`internal/lint`), registered by id against
the catalog `internal/lint/rules.tsv`. A rule iterates nodes by kind of the PSI-shaped CST
(`internal/syntax`, typed accessors in `internal/syntax/ast`), reports through its
`FileContext`, and reads the semantic model through the context when its catalog entry requires
types. Their tests are the golden snippet suites of `internal/harness` (`TestLintSnippets`,
`TestTypedLintSnippets`, docs/DEVELOPMENT.md).
