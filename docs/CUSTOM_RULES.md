# Custom rules without building Rust

Requirement: teams add project-specific, type-aware rules without a Rust toolchain or a
custom ktrs build, so CI stays "download one binary, run it".

## Prior art

| Tool | Mechanism | Type-aware | Build step |
|---|---|---|---|
| ast-grep (Rust) | YAML rules: code patterns with `$META` variables, `kind`/`has`/`inside`/`not`/`all`/`any` combinators, constraints, fixes | no | none |
| Semgrep | YAML patterns, metavariable constraints, typed metavariables | partly | none |
| go-ruleguard (Go) | rules file in a Go DSL loaded at runtime: `m.Match("$t.Now()").Where(m["t"].Type.Is("time.Time"))` | yes | none |
| Biome (Rust) | GritQL plugins (`.grit` files) | no | none |
| oxlint (Rust) | JS plugins with the ESLint API, executed in an embedded JS runtime; AST shared with JS without serialization | yes (via tsgolint) | none |
| deno lint (Rust) | JS plugins (ESLint-like visitor API) | no | none |
| golangci-lint (Go) | Go module plugins compiled into a custom binary | yes | **custom build** (the pain we avoid) |

Lessons: most project rules are "forbid/require this call/type/annotation shape", which a
declarative pattern language covers with zero runtime cost (ast-grep, ruleguard); the long
tail needs a real language, and embedding JS (oxlint, deno) is the proven way to ship that
without a build step. Type information is what makes rules precise (ruleguard).

## Design: two tiers, both configured in YAML next to detekt.yml

### Tier 1 — declarative pattern rules (`ktrs-rules.yml`)

```yaml
rules:
  - id: NoLocalDateNow
    message: "Use LocalDate.now(clock) with an injected Clock"
    severity: error
    excludes: ['**/test/**']
    match:
      call:                                  # resolved callee, not text
        callee: [java.time.LocalDate.now, java.time.LocalDateTime.now, java.time.Instant.now]
        argumentCount: 0
  - id: HttpClientNeedsTimeout
    message: "Configure a request timeout"
    match:
      call:
        callee: java.net.http.HttpRequest.Builder.build
        receiverType: java.net.http.HttpRequest.Builder   # subtype check
        notPrecededByCallOnSameReceiver: timeout
  - id: NoBlockingInSuspend
    match:
      pattern: "Thread.sleep($MS)"           # Kotlin code pattern with metavariables
      inside: { kind: FUN, modifier: suspend }
  - id: NoPasswordInLogs
    match:
      pattern: "$LOGGER.$LEVEL($MSG)"
      where:
        $LOGGER: { type: org.slf4j.Logger }
        $LEVEL: { regex: "info|warn|error|debug" }
        $MSG: { containsTemplateEntryNamed: [password, token, secret] }
```

- Matchers compile to native code paths over the kind-indexed CST plus the resolved model
  (callee symbol, receiver/argument types, annotations, smart casts), so a hundred YAML rules
  cost about as much as one built-in rule.
- Combinators follow ast-grep (`all`/`any`/`not`/`inside`/`has`), metavariables and pattern
  syntax follow ast-grep/Semgrep; type predicates follow ruleguard (`type`, `subtypeOf`,
  `nullable`, `annotatedWith`).
- `@Suppress("RuleId")`, `excludes`/`includes`, severities and reports behave exactly like
  built-in detekt rules. Rules without type predicates also run in the fast syntax-only mode.

### Tier 2 — script rules (`rules/*.js` / `.ts`)

For logic that patterns can't express, rules are JavaScript/TypeScript modules with an
ESLint-like API, run in an embedded engine (QuickJS) inside ktrs:

```js
export default {
  id: "NoSecretInSpanAttribute",
  visit: {
    // Called only for matching nodes; the engine pre-filters by node kind in Rust.
    CALL_EXPRESSION(node, ctx) {
      const callee = ctx.resolve(node);               // { fqName, receiverType, params }
      if (callee?.fqName !== "io.opentelemetry.api.trace.Span.setAttribute") return;
      const key = node.arguments[0];
      if (key && ctx.constantValue(key)?.match(/password|token|secret/))
        ctx.report(node, "Secrets must not be recorded in span attributes");
    },
  },
};
```

- Nodes/types are lazy handles into the Rust model (no tree serialization), and Rust only
  calls into JS for node kinds the rule subscribes to, keeping cost low (oxlint's approach).
- One engine instance per worker thread; scripts are compiled once.

### Tier 3 — Rust rule crates (existing)

Still available for maximal performance or when shipping a rule set as part of a custom
binary (`examples/custom-rules`), but never required.
