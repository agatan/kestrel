---
name: kestrel-rules
description: Configure the kestrel Kotlin linter and write project-specific custom rules (Tier-1 YAML patterns, Tier-2 JS/TS scripts, typed rules, cross-file two-phase rules, --base-ref change rules) with safe auto-fixes. Use when adding, debugging or reviewing .kestrel/config.yml, .kestrel/rules.yml or rule scripts (also the older kestrel.yml and kestrel-rules.yml), or when porting a detekt/ktlint/ArchUnit-style convention to kestrel.
---

# kestrel custom rules

Full key/API reference: [references/yaml-and-js-api.md](references/yaml-and-js-api.md).
Copy-paste recipes (all run against the real binary): [references/cookbook.md](references/cookbook.md).

## 1. Decision tree

Pick the **first** tier that can express the rule. Lower tiers run natively and are cheaper to review.

```
Is it a code shape (call, declaration, annotation, string, comment)?
├─ yes → Tier 1 YAML (`.kestrel/rules.yml`, `rules:`)
│        ├─ needs "which function is this really" / types / overrides / annotations?
│        │    → add `call:`, `type:`, `subtypeOf:`, `annotatedWith:`  (typed: runs only in `kestrel check`)
│        ├─ needs a change, not a state ("new API", "default removed")?
│        │    → `new:` / `changed:` + run with `--base-ref origin/main`
│        └─ auto-fixable by a template?  → `fix:` (replace/delete/insert/addImport/removeImport)
└─ no, needs logic (loops over members, computed names, maps, multi-node edits) →
     Tier 2 JS/TS script (`scripts: ['rules/*.js']`)
     ├─ needs types (resolved callee, receiver kind, `when` cases, class shape)?
     │    → `requiresTypes: true` + `ctx.semantic.*`        (runs only in `kestrel check`)
     ├─ needs facts from OTHER files (uniqueness, "never registered", single use)?
     │    → two-phase `collect` + `finish` (findings only, no fixes)
     ├─ needs the base revision (signature diff, removed default)?
     │    → `ctx.base.find(node)` / `ctx.isNew` / `ctx.isChanged` + `--base-ref`
     └─ shared helpers across rules? → `rules/lib/*.js` + `lib: ['rules/lib']` + `kestrel:std`
```

Rules of thumb:
- Regex needs lookahead/backrefs → Tier 2 (Tier 1 is RE2), or rewrite as `{ regex: a, not: { regex: ab } }`.
- Same rule, different files/messages/options → `extends:` instance, not a copy.
- A typed rule is precise but silent under `kestrel lint` (no classpath). If it must also run in a
  plain task, write a syntax-only fallback.

## 2. Quick setup

Layout (everything under `.kestrel/` at the project root; `kestrel lint`: the `--base` dir):

```
<project>/
  .kestrel/
    config.yml        # project settings: kestrel keys + rule configuration (detekt-config format)
    rules.yml         # custom rules, auto-loaded for every linted task
    rules/*.js        # Tier-2 rules (scripts:/lib: paths are relative to .kestrel/)
    rules/lib/        # shared helpers (never registered as rules)
    baseline.json     # the baseline when --baseline is not given
```

These three files are the whole configuration. Write new settings there, never into a
`detekt.yml`; see "Legacy detekt compatibility" below for projects that still have one.

`.kestrel/config.yml`:

```yaml
builtinRules: [style:MaxLineLength]   # default []: custom rules only; or all | detekt | ktlint | potential-bugs
# builtinRules: [detekt-2.0-alpha.7, ktlint]  # dialect preset: detekt's rule sets read in that
#   release's dialect (detekt-1.x, detekt-2.0-alpha.6 (default), detekt-2.0-alpha.7); one per list
style:                                # built-in rule options, detekt's config format
  MaxLineLength: { maxLineLength: 140 }
excludes: ['**/generated/**', 'build/**']  # files never linted (globs relative to the root)
failOnStaleBaseline: true     # stale baseline entries fail the run; needs a baseline, else exit 2
custom:                       # custom rule overrides, same format
  UseInjectedClock: { clockName: clock, excludes: ['**/test/**'] }
```

`kestrel check` lints every compilation's sources with the rules above: no detekt plugin or
`detekt.yml` needed.

`.kestrel/rules.yml`:

```yaml
ruleSet: custom                 # id for config.yml, @Suppress, reports (default: custom)
scripts: ['rules/*.js', 'rules/*.ts']
lib: ['rules/lib']
rules:
  - id: NoPrintln
    message: "use the logger"
    match: { pattern: "println($$$ARGS)", file: { path: '**/src/main/**' } }
    fix: "logger.info($$$ARGS)"
```

The rule configuration configures custom rules like built-ins and **wins** over the rules file:
`custom: { NoPrintln: { active: false, severity: warning, autoCorrect: false, excludes: [...] } }`.
Both commands read it from `.kestrel/config.yml`.

Migrating from detekt: `kestrel migrate-detekt --from detekt.yml [--detekt-version 2.0.0-alpha.7]`
writes `.kestrel/config.yml` from an existing `detekt.yml` (with `--detekt-version`, builtinRules
gets that release's dialect preset; rule sets of detekt plugins become comments to port to
`.kestrel/rules.yml`, unknown rules are reported and left out; `--dry-run` prints it, `--force`
overwrites). Then delete the detekt-specific flags from the project's kestrel invocations.

Legacy detekt compatibility (still read, never the place for new settings):
`kestrel lint --config detekt.yml` and `kestrel check --detekt-config FILE` (a detekt config
under `.kestrel/config.yml`); `--detekt-task NAME` / `detektTasks:` (lint Gradle detekt tasks,
each with its `detekt.yml`, instead of the compilations; `detekt.yml` at the root is read when
there are none); `--detekt-version` / `detektVersion:` (the dialect: use a builtinRules dialect
preset; a `detektVersion:` of another dialect than the preset exits 2); `.xml` baselines (detekt's
`baseline.xml`); `kestrel.yml` / `kestrel-rules.yml` at the root when the `.kestrel/` file is
absent, and a `kestrel-rules.yml` next to a task's `detekt.yml`. Do not keep both
`.kestrel/config.yml` and `kestrel.yml`: the root one is ignored.

Commands:

```sh
kestrel lint src/                          # no Gradle; syntax-only rules; typed rules are SKIPPED (warning)
kestrel lint --builtin-rules detekt src/   # plus the built-in detekt rules (default: none)
kestrel check . --custom-only              # custom rules only, whatever builtinRules: selects
kestrel lint --auto-correct src/           # write fixes
kestrel lint --rules extra.yml --rules one.js src/
kestrel lint --base-ref origin/main src/   # enable new:/changed:/ctx.base
./gradlew kestrelCheck                     # export model + type check + lint (typed rules run)
kestrel check . --fix                      # inner loop on the exported model (--auto-correct alias)
kestrel check . --base-ref origin/main
kestrel migrate-detekt --from config/detekt/detekt.yml --dry-run   # detekt.yml -> .kestrel/config.yml
./gradlew kestrelCheck -Pkestrel.baseRef=origin/main -Pkestrel.fix
```

Exit codes: `0` clean, `1` findings, `2` no verdict (load error, bad option, script throw, bad git ref).

CI on GitHub: the kestrel repository is a composite action (`uses: <owner>/kestrel@v0.4.1`, with
`reporter: github-pr-review` for inline review comments). It exports the model through the
release's init script, runs `kestrel check`, and turns on `--fail-on-stale-baseline` when
`.kestrel/baseline.json` exists. `mode: lint` runs `kestrel lint` without Gradle.

Baseline workflow:

```sh
kestrel check . --write-baseline .kestrel/baseline.json   # adopt: record current findings, report none
kestrel check . --fail-on-stale-baseline                  # CI: .kestrel/baseline.json applies; new findings or stale entries fail
kestrel lint --base . --fail-on-stale-baseline src/
kestrel check . --baseline other.json                     # another baseline replaces .kestrel/baseline.json
```

The baseline is kestrel's JSON (`{"kestrelBaseline": 1, "issues": [{"rule": "custom:NoSleep",
"file": "src/...", "signature": "...", "count": 2}]}`: no line numbers, sorted, one entry per
line). `--fail-on-stale-baseline` (or
`failOnStaleBaseline: true`) without a baseline exits 2; the flag with `--write-baseline` exits
2 too, while `failOnStaleBaseline: true` is ignored on a `--write-baseline` run. Run the stale check over every file the baseline covers: a
partial run reports the other files' entries as stale. Baselined findings are still
auto-corrected (detekt behavior), and a corrected finding leaves its entry stale. Two-phase
findings carry the anchor's signature, so they baseline like any other.

## 3. Authoring workflow

1. **Write the convention in one sentence** with a positive and a negative example. If you can't
   name the negative case, the rule will be noisy.
2. **Pick the tier** with §1. Start with Tier 1; promote only when YAML cannot express it.
3. **Create a scratch fixture** (`com.example.*` only) with ≥3 positives, ≥3 negatives, and the
   near-misses: same name on an unrelated class, the call inside a lambda / nested class, a
   nullable/aliased/imported-vs-qualified spelling, a non-ASCII string, a multi-line argument list.
4. **Run it** with the narrowest scope:
   - syntax-only: `kestrel lint --base fixture fixture/src` (`fixture/.kestrel/rules.yml`, or `--rules`);
   - typed: put the fixture in a module and run `kestrel check .`.
   Check exit code and that each finding's `line:col` is the node you meant.
5. **Add `fix:`** only when the edit is unambiguous. Then:
   - `--auto-correct` once → inspect `git diff` (imports sorted in? indentation? trailing commas?);
   - run again → must report **no new corrections** (idempotency). If ktlint keeps rewrapping,
     run until stable and keep the fix shorter.
   - compile the result (`kestrel check`) — a fix that breaks compilation is worse than no fix.
6. **Suppression**: add `@Suppress("RuleId")` on a positive → finding and fix disappear.
   Also try `@file:Suppress`, and for scripts any `aliases`.
7. **Performance**: time a full run before/after. Tier-2 cost is per visited node: subscribe to the
   narrowest kind, put a `KT_FILE` text gate first (`ctx.gate = node.text.includes("AuditLog")`),
   return early, never walk the whole tree from `KT_FILE`.
8. **Document**: `message` says what to do (it may use `$X` metavariables); `description` says why.

## 4. Pitfalls checklist

Load & config
- [ ] **Built-in detekt/ktlint rules are off by default**: only custom rules run unless
  `builtinRules:` (`.kestrel/config.yml`) or `--builtin-rules` selects some; `--custom-only`
  overrides it. With no active rule at all, `kestrel lint` exits 2 and `kestrel check` skips the lint.
- [ ] **Unknown keys are load errors** (YAML rule keys, `fix:` keys, `extends` entries, and JS
  default-export keys — only `id, description, requiresTypes, active, severity, aliases, visit,
  collect, finish`). No `options`, `autoCorrect` or `meta` in a JS export; options come from
  `.kestrel/config.yml` or an `extends:` instance.
- [ ] `aliases` (YAML or JS) is a name or list of non-empty names **without commas**.
- [ ] Rule ids are alphanumeric and start with a letter; ids are global across rules files.
- [ ] `.kestrel/rules.yml` (and a legacy `kestrel-rules.yml` next to a detekt config) is
  **auto-loaded**; also passing it with `--rules` → "rule … is already defined by another rules
  file".
- [ ] A Tier-1 matcher must name what to visit: `kind`, `pattern`, `call`, or a kind-implying key;
  otherwise load fails ("cannot tell which nodes to visit").
- [ ] `options:` names can't be rule settings (`active, severity, includes, excludes, aliases, autoCorrect`);
  a `${options.x}` that is missing/non-scalar fails the run (exit 2).

Matching
- [ ] **RE2, not Java regex**: no lookaround, backrefs, atomic/possessive; `\p{Han}` not `\p{IsHan}`.
  The load error tells you the alternative.
- [ ] `name:` / `regex:` are **contains** matches: anchor with `$`/`^` (`name: 'RepositoryImpl$'`).
- [ ] Written-type keys (`returnType`, `parameterType`, `propertyType`, `supertype`) match the
  **whole** normalized type text: `Boolean` ≠ `Boolean?`; `Repository<User>` needs `'Repository<.*>'`.
- [ ] `supertype:` matches the type **without constructor arguments**: `object Orders : Table("orders")`
  is `supertype: Table`, never `'Table\("orders"\)'` (use `has:`/`argument:` for the args).
- [ ] `callee:` matches the resolved callee **or any declaration it overrides, transitively**
  (`com.example.db.TransactionalDb.transaction` catches `ExposedDb.transaction`), not same-named
  members of unrelated classes. Constructors are `a.B.<init>`.
- [ ] Typed predicates (`call`, `type`, `subtypeOf`, `annotatedWith`, typed `returnType`) and
  `requiresTypes: true` scripts **do not run under `kestrel lint`** (one warning line); verify them
  with `kestrel check`. `insideLoop` turns type resolution on in typed tasks.
- [ ] A bare `call:` visits `CALL_EXPRESSION` only; property access is `kind: REFERENCE_EXPRESSION`.
- [ ] Template metavariables must be bound by **every** match: not from `not`/`inside`/`has`,
  not `$_`/`$$$`, and in `any` only those every alternative binds.

Fixes
- [ ] **`part.offset(i)` for byte offsets.** `range`/`replaceRange` are UTF-8 byte offsets; JS
  indices are UTF-16. `node.range[0] + raw.indexOf(s)` is wrong as soon as the line has `ユーザー`.
  Non-boundary offsets throw `TypeError` (exit 2).
- [ ] `addArgument` and `removeArgument` each rewrite the **whole argument list**: two of them on
  one call in one fix overlap → `TypeError`. Build the list yourself with `ctx.fix.replace`.
- [ ] `node.argument(...)`/`valueArguments` live on the `CALL_EXPRESSION` (or annotation /
  supertype call), not on the `DOT_QUALIFIED_EXPRESSION` around it.
- [ ] `removeImport` / `removeImportIfUnused` never removes operator-convention imports
  (`plus`, `get`, `contains`, `compareTo`, `getValue`/`setValue`/`provideDelegate`, `invoke`,
  `iterator`/`next`/`hasNext`, `componentN`), and keeps the import if the word appears anywhere
  else (strings and comments count). Several fixed uses in one run keep it: let ktlint clean up.
- [ ] `addImport` is skipped when the name is already visible (same import, star, same package,
  default imports) and the **whole fix is not made** if a different `C` is imported.
- [ ] Overlapping fixes (nested matches) apply one per run; the rest stay reported. Lines pushed
  past `max_line_length` are rewrapped by ktlint, possibly over **several runs** — rerun
  `--auto-correct` until nothing new is corrected.
- [ ] A fix that changes nothing → finding reported as not correctable. Suppressed findings lose
  their fix; `autoCorrect: false` in `.kestrel/config.yml` disables it.

Scripts
- [ ] `ctx.semantic` is `null` unless `requiresTypes: true`; calls/`whenInfo` can return `null` — guard.
- [ ] Module top-level state is shared by the rules of one engine: keep per-file state on `ctx`.
- [ ] A regex **literal** containing a quote char fails to load ("unterminated string"): use
  `new RegExp('...')`.
- [ ] TS: `enum`, `namespace`, decorators are rejected (type-stripping only). No dynamic `import()`,
  no bare specifiers (`lodash`, `node:fs`), no paths outside the rules dirs.
- [ ] Each evaluation/dispatch has a 30 s timeout; a throw stops the whole run (exit 2).

Two-phase & base
- [ ] `ctx.emit(key, data, anchor?)`: `data` must be **strict JSON** (no `undefined` inside,
  `NaN`, `Map`, class instances, functions, cycles) — else `TypeError` naming the path.
- [ ] `finish(index, ctx)` runs **even when nothing was emitted** (`index.keys()` is `[]`);
  no `ctx.semantic`, no fixes, report with `ctx.reportAt(entry, msg)`. A rule has `visit` **or**
  `collect`+`finish`.
- [ ] Under `kestrel check`, the index is per lint group (tasks with identical settings): two tasks
  with different configs never see each other's facts.
- [ ] **No `--base-ref` → `new:`/`changed:` rules don't run, `ctx.base` is `null`,
  `ctx.isNew`/`isChanged` are `false`.** They pass silently; wire `--base-ref origin/main` in CI
  (fetch the ref: shallow clones lack it → exit 2). Renamed/moved files are entirely new;
  renaming or adding a parameter makes the function new.

## 5. Review checklist for a rule PR

- Fixture covers positives, negatives, near-misses; outputs pasted in the PR.
- `--auto-correct` diff shown, second run clean, code still compiles.
- `@Suppress("Id")` works; message actionable; `excludes` for tests/generated code where needed.
- Typed rules verified with `kestrel check` on a typed task, not just `kestrel lint`.
- Run time delta measured on the real project.
