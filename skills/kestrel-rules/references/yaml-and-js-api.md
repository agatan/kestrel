# kestrel custom rules: YAML and JS API reference

Exact surface of Tier 1 (`.kestrel/rules.yml`) and Tier 2 (JS/TS scripts). Unknown keys are load
errors everywhere. "Typed" = needs type resolution (`kestrel check` on a detekt task with a
classpath); typed rules are skipped under `kestrel lint`.

## 1. Rules file (`.kestrel/rules.yml`)

| Top-level key | Meaning |
|---|---|
| `ruleSet` | rule set id (default `custom`): detekt.yml section, report suffix `[custom:Id]` |
| `rules` | list of pattern rules and `extends` instances |
| `scripts` | script paths relative to the file; `*` globs in the file name (`rules/*.js`, `.ts`, `.mjs`, `.mts`) |
| `lib` | directories whose files are never registered as rules |

Loaded automatically: `.kestrel/rules.yml` of the project root (`kestrel check`) or `--base dir`
(`kestrel lint`) for every linted file, plus a `kestrel-rules.yml` next to the detekt config
(`kestrel check`'s tasks, `kestrel lint --config detekt.yml`; at the root only without
`.kestrel/rules.yml`); more with `--rules file.yml|rule.js` (repeatable). The same rule id twice is
an error.

### Pattern rule keys

| Key | Meaning |
|---|---|
| `id` | required; alphanumeric, starts with a letter; the `@Suppress` name and detekt.yml key |
| `message` | required; may use `$X` / `$$$X` of the match |
| `description` | why the rule exists |
| `severity` | `error` (default) \| `warning` \| `info` |
| `active` | default `true` |
| `includes` / `excludes` | detekt path globs |
| `aliases` | extra `@Suppress` names (string or list, no commas) |
| `match` | the matcher (§2), required |
| `fix` | auto-fix (§3) |
| `options` | default option values for `${options.name}`; names cannot be `active`, `severity`, `includes`, `excludes`, `aliases`, `autoCorrect` |

### `extends` instance keys

`id`, `extends: <ruleId>` (pattern, script or another instance, any order, same file), `message`,
`description`, `active`, `severity`, `includes`, `excludes`, `aliases`, `options`. Inherits `match`,
`fix`, `message`, `description`, `severity` (pattern) or the script, its `severity` and
`autoCorrect` default (script). Does **not** inherit `active`, `includes`, `excludes`, `aliases`,
nor the base's detekt.yml entry. Pattern `options:` merge over the base's; script instance
`options:` are its own and seen as `ctx.options`. Built-in rules cannot be extended.

## 2. Matchers (`match:`)

A matcher is a mapping; all its keys must match the same node (AND).

### Structure

| Key | Matches | Typed |
|---|---|---|
| `pattern: "<kotlin>"` | code shape; `$X` one node, `$_` unbound, `$$$X`/`$$$` a sequence; a repeated `$X` must be equal text; whitespace, comments, list commas ignored | no |
| `kind: K` | node kind (`CALL_EXPRESSION`, `DOT_QUALIFIED_EXPRESSION`, `REFERENCE_EXPRESSION`, `FUN`/`FUNCTION`, `PROPERTY`, `CLASS`, `OBJECT_DECLARATION`, `VALUE_PARAMETER`, `STRING_TEMPLATE`, `WHEN`, `LAMBDA_EXPRESSION`, `EOL_COMMENT`, `BLOCK_COMMENT`, `KDOC`, ...) | no |
| `regex: re` | node text **contains** a match (RE2) | no |
| `name: re` | declaration name contains a match | no |
| `modifier: m` | declaration has the modifier keyword (`suspend`, `private`, `data`, ...) | no |
| `all: [m...]` / `any: [m...]` / `not: m` | combinators; `any` visits the union of its alternatives' kinds | — |
| `inside: m` / `has: m` | some ancestor / descendant matches | — |
| `directlyInside: m` / `child: m` | parent / a child matches, looking through wrappers (`BLOCK`, `CLASS_BODY`, `PRIMARY_CONSTRUCTOR`, `VALUE_PARAMETER_LIST`, `VALUE_ARGUMENT_LIST`, `VALUE_ARGUMENT`, `LAMBDA_ARGUMENT`, `FUNCTION_LITERAL`, `THEN`, `ELSE`, `BODY`, `CONDITION`, `LOOP_RANGE`, `PARENTHESIZED`, `ANNOTATED_EXPRESSION`, `LABELED_EXPRESSION`) | — |
| `where: { $X: m }` | constraints on metavariables of the matcher's pattern(s) | — |

### Declarations and literals (syntax)

| Key | Visits | Matches |
|---|---|---|
| `returnType: re` | `FUN`, getter | whole written return type (getter falls back to the property type) |
| `parameterType: re` | `VALUE_PARAMETER` | whole written type |
| `propertyType: re` | `PROPERTY`, ctor `val`/`var` | whole written type |
| `supertype: re` | `CLASS`, `OBJECT_DECLARATION` | whole text of a written supertype, **without constructor args** |
| `defaultValue: m` | `VALUE_PARAMETER` | default value expression matches |
| `hasDefault: bool` | `VALUE_PARAMETER` | has / lacks a default |
| `stringValue: re` or `{ regex }` | `STRING_TEMPLATE` | unescaped content without quotes; never matches strings with `$x`/`${}` |
| `argument: { name, index, named, value }` | calls, annotations, supertype ctor calls | some written argument: `name` (`name = ...`), `index` (0-based, trailing lambda last), `named: bool`, `value: m` |
| `insideLoop: true \| false \| { functions, callees }` | any | in a `for`/`while`/`do` body or condition, or a lambda passed to a loop function (`forEach`, `map`, `filter`, `fold`, `repeat`, ...); `functions` replaces the names, `callees` (globs, typed) default `kotlin.collections.*`, `kotlin.sequences.*`, `kotlin.text.*`, `kotlin.repeat`, `java.lang.Iterable.forEach`, `java.util.Map.forEach` |

Written type text drops comments/annotations and normalizes whitespace: `Map<String, Int>`, `String?`,
`(Int) -> Unit`, `suspend () -> Unit`.

### Types (typed)

| Key | Matches |
|---|---|
| `type: a.B` (or list) | expression type is a subtype of the classifier, ignoring nullability and type args; on `CLASS`/`OBJECT_DECLARATION`: the declared class |
| `type: { is, subtypeOf, notSubtypeOf, nullable, platform }` | `is` exact class; `nullable` = can be null (marked, platform, nullable bound); `platform` Java platform type |
| `subtypeOf: a.B` / `notSubtypeOf: a.B` | shorthand for `type: { subtypeOf / notSubtypeOf }`; on a class: itself or any transitive supertype |
| `annotatedWith: a.b.Ann` | declared symbol, or called/referenced declaration, has the annotation |
| `returnType` / `parameterType` / `propertyType: { text, is, subtypeOf, notSubtypeOf, nullable, platform }` | declared **or inferred** type (`fun f() = true` matches `{ is: kotlin.Boolean }`); `text` is the regex form |

### Calls (`call:`, typed)

| Key | Meaning |
|---|---|
| `callee` | FQ name(s) of the resolved callee or of a declaration it overrides, directly or transitively; `*` wildcard; constructors `a.B.<init>` |
| `receiver` | `explicit` \| `implicit` (implicit `this` of class/object/extension/lambda-with-receiver) \| `none` |
| `receiverType` | type of the extension receiver, else the dispatch receiver |
| `returnType` | substituted return type |
| `argumentCount` | arguments written at the call site (trailing lambda included) |
| `missingArgument` | parameter name(s) not passed |
| `arguments` | `{ <param name or index>: matcher }` on the mapped argument expressions (may bind metavariables) |
| `annotatedWith` | the callee is annotated |

The matched node of a bare `call:` is the `CALL_EXPRESSION` (`now()`), not the qualified
`LocalDate.now()`; use `pattern:` when the fix must replace the receiver too.

### Comments, KDoc, files

| Key | Matches |
|---|---|
| `comment: re` | an attached (leading or trailing) comment whose content (no `//`, `/* */`, `*`) matches |
| `comment: { regex, position: leading \| trailing \| any, maxBlankLines }` | same, by position; no `regex` = any attached comment. Leading = directly before the first token (annotations included), ≤ `maxBlankLines` (default 0) blank lines; a comment ending a code line belongs to that line |
| `kdoc: true \| false` | has / lacks KDoc |
| `kdoc: { regex, hasTag, tagSubjects }` | KDoc content matches; has each tag in `hasTag` (`property`, `param`, ...); tags name each of `tagSubjects` (`$X` = text bound to `X`) |
| `kind: EOL_COMMENT \| BLOCK_COMMENT \| KDOC` | the comment token itself (`regex` sees the markers) |
| `file: { path, notPath, name, package }` | `path`/`notPath` detekt globs on the project-relative path; `name` regex on file name; `package` regex |

### Base revision (needs `--base-ref`)

| Key | Matches |
|---|---|
| `new: true \| false` | declaration absent from / present in the base revision |
| `changed: true \| false` | new or text changed (comments and whitespace ignored; annotations and trailing commas count) |

Needs a `kind` or `pattern`. Without `--base-ref` the whole rule does not run.

### Regex dialect

RE2 (Go): linear time; no lookaround, backreferences, atomic groups, possessive quantifiers; Unicode
scripts `\p{Han}`, `\p{Hiragana}`, `\p{Katakana}`. Exclusions: `{ regex: foo, not: { regex: foobar } }`.

## 3. Tier-1 fixes (`fix:`)

| Key | Effect |
|---|---|
| `fix: "<template>"` | short form of `replace` |
| `replace: "<template>"` | replace the matched node |
| `delete: true` | remove the node (and its line when alone on it) |
| `insertBefore` / `insertAfter: "<template>"` | insert around the node; not with `replace`/`delete` |
| `addImport: a.b.C` or list | literal FQ names (no templates); skipped if `C` is already visible; the whole fix is skipped if another `C` is imported |
| `removeImport: a.b.C` or list | remove exact import when the fixed file no longer mentions `C`; never operator-convention names |

Templates: `$X` = bound text; `$$$X` = source from first to last bound node (empty for none);
`${options.name}` = effective option (detekt.yml entry over `options:`), string/number/bool only.
Other `$` text is literal, so Kotlin string templates pass through.

Application: `--auto-correct` (`kestrel lint`) / `--fix` (`kestrel check`). All edits of a fix
apply together or not at all; fixes apply in one pass in offset order; an overlapping fix waits
for the next run; identical edits (same import) apply once. Suppressed findings lose their fix;
baselined findings are still corrected; `autoCorrect: false` disables. A corrected finding does
not fail the build.

## 4. Tier-2 script module

```js
export default {
  id: "RuleId",               // required
  description: "why",
  requiresTypes: false,       // true: ctx.semantic available; runs only with type resolution
  active: true,
  severity: "error",          // error | warning | info
  aliases: ["OldName"],       // string or array, no commas
  visit: { KT_FILE(node, ctx) {}, CALL_EXPRESSION(node, ctx) {} },
  // or, two-phase (never together with visit):
  // collect: { OBJECT_DECLARATION(node, ctx) { ctx.emit(key, data, anchor) } },
  // finish(index, ctx) { ctx.reportAt(entry, msg) },
};
```

Allowed export keys: exactly `id`, `description`, `requiresTypes`, `active`, `severity`,
`aliases`, `visit`, `collect`, `finish`. Handlers are keyed by node kind (unknown kinds are load
errors) and run in key order per file; `ctx` is per rule and file.

### `ctx` (visit)

| Member | Meaning |
|---|---|
| `ctx.report(node, message, fix?)` | finding on a node, `Comment` or `KDoc`; `fix` = one edit or an array (all or nothing) |
| `ctx.fix.*` | edit builders (below) |
| `ctx.options` | the rule's config entry as a JS object |
| `ctx.option(name, default)` | value or `default` when unset/null; with an array default, a string is split on commas |
| `ctx.file` | `path` (project-relative, `/`), `name`, `extension` (`kt`/`kts`), `packageName` (`""` root), `imports` (`[{ fqName, alias, star }]`, no `.*`), `isScript`, `comments` (all, text order) |
| `ctx.semantic` | typed API (below) or `null` unless `requiresTypes: true` |
| `ctx.base` | `null` without `--base-ref` or for a file absent in the base; else `{ file: { path, packageName, text, root }, find(node) }` |
| `ctx.isNew(node)` / `ctx.isChanged(node)` | declaration absent in base / new or changed; `false` without `--base-ref` |

### `ctx.fix` builders

| Builder | Edit |
|---|---|
| `replace(node, text)` | replace node text (node, Comment or KDoc) |
| `delete(node)` | remove node text |
| `insertBefore(node, text)` / `insertAfter(node, text)` | insert around the node |
| `replaceRange(start, end, text)` | replace bytes `[start, end)`; **UTF-8 byte offsets** as `node.range` reports |
| `addImport(fqName)` | as Tier-1 `addImport` |
| `removeImportIfUnused(fqName)` | as Tier-1 `removeImport` |
| `addArgument(call, text)` | append to the call's parentheses: `f()`→`f(x)`, `f(a)`→`f(a, x)`, `f(a,)`→`f(a, x,)`, one-per-line lists get a new line, `f { }`→`f(x) { }`; also on a qualified expression selecting the call |
| `removeArgument(call, nameOrIndex)` | remove an argument and its comma; a trailing comma stays |

`TypeError` (exit 2, nothing written for that lint): range outside the file / `start > end` / not on
a UTF-8 boundary, overlapping edits within one fix (e.g. `addArgument` + `removeArgument` on one
call), a value not built by `ctx.fix`, a non-FQ import, `addArgument`/`removeArgument` on a
non-call or a missing argument. A fix that changes nothing is ignored (not correctable).

### Node (`node.*`)

Core: `kind`, `text`, `range` (`[start, end]` bytes), `parent`, `children` (no trivia), `name`,
`callee` (calls), `receiver` / `selector` (qualified expressions), `arguments` (call argument
expressions), `comments` → `{ leading, trailing, kdoc }`, `getComments({ maxBlankLines })`,
`is(kind)`, `equals(other)`, `toString()`.

Helpers (syntax only; `null`/`[]` where they don't apply):

| Property | Meaning |
|---|---|
| `stringValue` | unescaped content of a `STRING_TEMPLATE` without templates, else `null` |
| `stringParts` | per entry: `{ literal, raw, range, offset(i) }` (text/escape; `offset(i)` = byte offset of UTF-16 index `i` of `raw`) or `{ expr, range }` (`$x` / `${}`) |
| `valueArguments` | `[{ name, expr, node, spread }]` of the parentheses (call, annotation, supertype call) |
| `trailingLambda` | `LAMBDA_EXPRESSION` after the parentheses, or `null` |
| `argument(nameOrIndex, index?)` | named arg; i-th written arg (trailing lambda last); `("sep", 0)` named else positional 0 |
| `modifiers` | modifier keywords as written (annotations excluded) |
| `annotations` | `[{ shortName, name, useSiteTarget, text, arguments, node }]` |
| `supertypes` | `[{ text, name, shortName, typeReference, node, isCall, arguments, delegate }]` |
| `typeReference` | declared type (property, parameter, return type, typealias RHS) |
| `defaultValue` | parameter default expression |
| `initializer` | property initializer |
| `body` | function/accessor/ctor body, `CLASS_BODY`, lambda/`init` block, loop body |
| `isExpressionBody` | declared with `= expr` |

`Comment`: `kind` (`line`/`block`/`kdoc`), `text`, `content`, `range`, `node`, `kdoc`.
`KDoc`: `summary`, `sections` (`[{ tag, subject, text }]`), `tags(name)`, `content`, `text`, `range`, `node`.
Comment kinds in `visit`: `EOL_COMMENT`, `BLOCK_COMMENT`, `KDOC` (node kind `DOC_COMMENT`; `is("KDOC")` is true).
Base nodes (`ctx.base.find`, `ctx.base.file.root`): `kind`, `text`, `range`, `parent`, `children`, `name`, `is`, `equals`, `toString` (no semantics).

### `ctx.semantic` (typed)

| Function | Returns |
|---|---|
| `call(node)` | `{ kind: "function"\|"variable"\|"reference", fqName, symbol, dispatchReceiver, extensionReceiver, dispatchReceiverKind, extensionReceiverKind, implicitReceiverSymbol, returnType, arguments: [{ node, parameter }], typeArguments, implicitInvoke }` or `null` |
| `typeOf(node)` | type of an expression (after smart casts) or type reference |
| `reference(node)` / `declaration(node)` | symbol referenced / declared |
| `whenInfo(node)` | on `WHEN`: `{ subjectType, subjectKind: "enum"\|"sealed"\|"boolean"\|"other", hasElse, entries, coveredEntries, missingEntries, exhaustive }`, else `null` |
| `diagnostics(node)` | `[{ factory, message }]` |

Receiver kinds: `"explicit"`, `"implicitThis"` (class/object/extension `this`),
`"implicitLambdaReceiver"` (`with(x) { f() }`, `fun X.() {}` literals), `"none"`.
`implicitReceiverSymbol`: the class/object, extension function, or lambda (kind `AnonymousFunction`).

Type: `fqName`, `nullable` (written `?`), `canBeNull`, `platform`, `arguments`, `isSubtypeOf(fq)`, `classSymbol`, `toString()`.

Symbol: `kind`, `name`, `fqName`, `id`, `containingClass` (FQ string), `origin` (`Source`, `Library`,
`JavaLibrary`, ...), `visibility`, `modality`, `modifiers`, `isExtension`, `annotations`
(`[{ fqName, arguments }]`), `hasAnnotation(fq)`, `parameters` (`[{ name, type, hasDefaultValue, vararg }]`),
`returnType`, `overridden`, `allOverridden`, `supertypes`, `isSubtypeOf(fq)`, `classKind`
(`class`/`interface`/`enum`/`enumEntry`/`object`/`annotation`/`null`), `isData`, `isValue`,
`isSealed`, `isCompanion`, `members({ inherited })`, `enumEntries`, `sealedSubclasses`, `equals`.

### Two-phase (`collect` / `finish`)

- `collect` handlers = `visit` handlers with `ctx.emit` instead of `ctx.report`/`ctx.fix`;
  `ctx.options`, `ctx.option`, `ctx.semantic`, `ctx.file` as in `visit`.
- `ctx.emit(key, data?, anchor?)`: `key` stringified; `data` strict JSON (default `null`);
  `anchor` a node of the file (default: visited node).
- `finish(index, ctx)`: once per run (per lint group under `kestrel check`), also with an empty index.
  `index.keys()` (sorted), `index.get(key)` (`[]` if none), `index.entries()`. Entry:
  `{ key, data, file, range, line, col, module }` (`module` = Gradle path under `kestrel check`,
  nearest build-file dir under `kestrel lint`). Sorted by file, then offset.
- `ctx.reportAt(entry | { file, range }, message)`; `ctx.options`, `ctx.option`; `ctx.semantic` is `null`; no fixes.
- Suppression at the anchor drops findings, but suppressed files still contribute facts. Excluded
  files contribute none. Facts are cached per file under `kestrel check`.

### Modules

- `scripts:` files with a `default` export are rules; without one they are libraries; files under
  `lib:` are never rules. `--rules x.js` must export a rule.
- Specifiers: `kestrel:std` or relative paths (`./lib/x.js`; `./x.js` also finds `x.ts`; no
  extension tries `.js`, then `.ts`). Rejected: bare specifiers, absolute paths, paths outside the
  rules dirs, cycles, missing exports, dynamic `import()`, import attributes,
  destructuring `export const`.
- A library runs once per engine; its top-level state is shared by the rules importing it. Keep
  per-file state on `ctx`.
- `kestrel:std`: `camelToSnake("parseHTTPResponse")` → `parse_http_response`,
  `snakeToCamel("created_at")` → `createdAt`, `isScreamingSnake(s)`, `isCamel(s)`.
- TypeScript is type-stripped; `enum`, `namespace`, decorators are rejected.
