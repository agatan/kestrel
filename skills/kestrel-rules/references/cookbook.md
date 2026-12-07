# kestrel rules cookbook

Every recipe was run against the kestrel binary: the expected output under each one is real.
The syntax-only recipes (2-5, 7, 8) were rerun with `kestrel lint` on the tree that added this
skill (the ktrs -> kestrel rename on top of `acf6e5c9`), with built-in rules off by default. Recipes 1 and 6 are typed and were checked through the typed lint
harness, which is what `kestrel check` runs; under `kestrel lint` they are skipped.

Layout used below:

```
.kestrel/rules.yml
.kestrel/rules/*.js
.kestrel/rules/lib/tables.js
```

```yaml
# .kestrel/rules.yml (header shared by all recipes; paths are relative to .kestrel/)
ruleSet: custom
scripts: ['rules/*.js']
lib: ['rules/lib']
rules: []   # recipes append here
```

---

## 1. Typed: no transactions inside `*RepositoryImpl`, direct calls and wrappers

```yaml
  - id: NoTransactionInRepositoryImpl
    message: "repositories must not open transactions; the use case owns the boundary"
    match:
      kind: CALL_EXPRESSION
      any:
        - call: { callee: com.example.db.transaction }                   # top-level fun
        - call: { callee: com.example.db.TransactionalDb.transaction }   # + every override (ExposedDb...)
        - call: { callee: '*.transaction', receiverType: com.example.db.TransactionalDb }
      inside: { kind: CLASS, name: 'RepositoryImpl$' }
```

```kotlin
package com.example.db

interface TransactionalDb { fun <T> transaction(block: () -> T): T }
class ExposedDb : TransactionalDb { override fun <T> transaction(block: () -> T): T = block() }
class Other { fun <T> transaction(block: () -> T): T = block() }
fun <T> transaction(block: () -> T): T = block()

class UserRepositoryImpl(private val db: ExposedDb, private val o: Other) {
    fun a() = transaction { 1 }       // reported
    fun b() = db.transaction { 2 }    // reported: ExposedDb.transaction overrides TransactionalDb.transaction
    fun c() = o.transaction { 3 }     // not reported: unrelated class, same name
}
class UserService(private val db: ExposedDb) {
    fun ok() = db.transaction { 4 }   // not reported: not a repository
}
```

```
9:15  NoTransactionInRepositoryImpl ...
10:18 NoTransactionInRepositoryImpl ...
```

Why it is robust: `callee` resolves through imports, aliases and overrides; the `receiverType`
alternative catches wrappers declared on subtypes. Anchor `name` with `$` (it is a contains match).

---

## 2. Tier-1 auto-fix with `${options.*}` and `addImport`

```yaml
  - id: UseInjectedClock
    message: "Instant.now() ignores the injected clock"
    options: { clockName: clock }          # override: custom: { UseInjectedClock: { clockName: c } }
    match:
      pattern: Instant.now()
      inside: { kind: CLASS, name: 'Service$' }
    fix: "Instant.now(${options.clockName})"

  - id: SleepInSuspend
    message: "Thread.sleep($MS) blocks the coroutine's thread; use delay($MS)"
    match:
      pattern: Thread.sleep($MS)
      inside: { kind: FUN, modifier: suspend }
      not: { inside: { kind: LAMBDA_EXPRESSION } }
    fix:
      replace: "delay($MS)"
      addImport: kotlinx.coroutines.delay  # literal FQ name; inserted in sorted position
```

```kotlin
class OrderService {
    fun now() = Instant.now()          // -> Instant.now(clock)
    fun ok() = Instant.now(clock)      // not matched (pattern has no args)
    suspend fun waitABit() {
        Thread.sleep(100)              // -> delay(100) + import kotlinx.coroutines.delay
        run { Thread.sleep(5) }        // not matched: inside a lambda
    }
}
```

---

## 3. Tier-2 atomic multi-edit fixes

### 3a. `addArgument` + `addImport` in one fix

```js
// rules/AuditNeedsClock.js — AuditLog.record(...) must pass `clock = SystemClock.UTC`.
export default {
  id: "AuditNeedsClock",
  description: "AuditLog.record needs an explicit clock",
  visit: {
    KT_FILE(node, ctx) {                      // first: cheap per-file gate on ctx
      ctx.gate = node.text.includes("AuditLog");
    },
    CALL_EXPRESSION(node, ctx) {
      if (!ctx.gate || node.callee?.text !== "record") return;
      const q = node.parent;
      if (q?.kind !== "DOT_QUALIFIED_EXPRESSION" || q.receiver?.text !== "AuditLog") return;
      if (node.argument("clock") !== null) return;   // argument() lives on the CALL_EXPRESSION
      ctx.report(node, "pass clock = SystemClock.UTC", [
        ctx.fix.addArgument(node, "clock = SystemClock.UTC"),
        ctx.fix.addImport("com.example.time.SystemClock"),
      ]);
    },
  },
};
```

Result of `--auto-correct`:

```kotlin
import com.example.audit.AuditLog
import com.example.time.SystemClock          // added, sorted
...
AuditLog.record("placed", clock = SystemClock.UTC)
AuditLog.record("ok", clock = SystemClock.UTC)   // untouched (already passes it)
AuditLog.record(
    "multi",
    "line",
    clock = SystemClock.UTC,                      // one-per-line list: new line, trailing comma kept
)
```

Do not combine `addArgument` and `removeArgument` on one call in one fix (both rewrite the whole
list → `TypeError`). Use `ctx.fix.replace(node, newCallText)` instead.

### 3b. `replaceRange` with UTF-8 offsets (`part.offset(i)`)

```js
// rules/EmailSpelling.js — "e-mail" -> "email" in string literals, also next to non-ASCII text.
const WRONG = "e-mail";
const RIGHT = "email";

export default {
  id: "EmailSpelling",
  visit: {
    STRING_TEMPLATE(node, ctx) {
      const edits = [];
      for (const part of node.stringParts ?? []) {
        if (part.raw === undefined) continue; // `$x` / `${...}` entry
        for (let i = part.raw.indexOf(WRONG); i >= 0; i = part.raw.indexOf(WRONG, i + WRONG.length)) {
          // part.offset(i): UTF-8 byte offset of UTF-16 index i of `raw`
          edits.push(ctx.fix.replaceRange(part.offset(i), part.offset(i + WRONG.length), RIGHT));
        }
      }
      if (edits.length > 0) ctx.report(node, `write "${RIGHT}", not "${WRONG}"`, edits);
    },
  },
};
```

```kotlin
val a = "ユーザーの e-mail を確認 e-mail"   // -> "ユーザーの email を確認 email"  (both, one finding)
val b = "e-mail: $name"                    // -> "email: $name"
val c = "email ok"                         // not reported
```

`node.range[0] + raw.indexOf(...)` would corrupt line `a` (UTF-16 index ≠ byte offset).

---

## 4. Shared helper library (`rules/lib/*.js` + `kestrel:std`)

```js
// rules/lib/tables.js — no default export, under `lib:` → never a rule.
import { snakeToCamel } from "kestrel:std";

export const isTable = (obj) => obj.supertypes.some((s) => s.shortName === "Table");

export function columnsOf(tableObject) {
  return (tableObject.body?.children ?? [])
    .filter((p) => p.kind === "PROPERTY")
    .flatMap((p) => {
      const column = p.initializer?.argument("name", 0)?.stringValue;
      return column == null ? [] : [{ property: p.name, column, expected: snakeToCamel(column), node: p }];
    });
}
```

```js
// rules/ColumnPropertyNames.js
import { columnsOf, isTable } from "./lib/tables.js";

export default {
  id: "ColumnPropertyNames",
  description: "A column property is the camelCase of its SQL name",
  visit: {
    OBJECT_DECLARATION(node, ctx) {
      if (!isTable(node)) return;
      for (const c of columnsOf(node)) {
        if (c.property !== c.expected) ctx.report(c.node, `column "${c.column}" should be \`${c.expected}\``);
      }
    },
  },
};
```

```kotlin
object Orders : Table("orders") {
    val id = integer("id")                     // ok
    val created_at = datetime("created_at")    // column "created_at" should be `createdAt`
}
```

No fix on purpose: renaming a property needs every reference updated.

---

## 5. Comment / KDoc enforcement

```yaml
  - id: ColumnNeedsDoc
    message: "missing @property $NAME in the table's KDoc"
    match:
      pattern: val $NAME = $_
      inside:
        kind: OBJECT_DECLARATION
        supertype: Table                       # syntax-only; typed alternative: subtypeOf: com.example.db.Table
        not: { kdoc: { hasTag: property, tagSubjects: [$NAME] } }

  - id: CascadeNeedsReason
    message: "ReferenceOption.CASCADE needs a reason comment on the line above"
    match:
      kind: PROPERTY
      has: { pattern: ReferenceOption.CASCADE }
      not: { comment: { position: leading } }

  - id: TodoNeedsTicket
    message: "TODO needs a ticket: TODO(#123)"
    match:
      kind: EOL_COMMENT
      regex: 'TODO'
      not: { regex: 'TODO\(#\d+\)' }           # RE2 has no lookahead: exclude with not:
```

```kotlin
/**
 * Orders.
 *
 * @property id the id
 */
object Orders : Table("orders") {
    val id = integer("id")                                                        // documented
    val createdAt = datetime("created_at")                                        // missing @property createdAt
    // owner deletion removes the order history
    val ownerId = reference("owner_id", Users.id, onDelete = ReferenceOption.CASCADE)  // has reason
    val userId = reference("user_id", Users.id, onDelete = ReferenceOption.CASCADE)    // needs reason
}
// TODO fix this          <- reported
// TODO(#42) tracked      <- ok
```

`val $NAME = $_` does not match `val x: Int = 1` (the pattern has no type); add a second
alternative under `any:` if typed properties count.

---

## 6. Typed `whenInfo` exhaustiveness and implicit receivers

```js
// rules/RoleWhen.js
export default {
  id: "ExplicitRoleBranches",
  requiresTypes: true,
  visit: {
    WHEN(node, ctx) {
      const w = ctx.semantic.whenInfo(node);
      if (!w || w.subjectKind !== "enum" || !w.hasElse) return;
      if (!w.subjectType?.isSubtypeOf("com.example.Role")) return;
      if (w.missingEntries.length > 0) ctx.report(node, `else hides ${w.missingEntries.join(", ")}: list every Role`);
    },
    CALL_EXPRESSION(node, ctx) {
      const c = ctx.semantic.call(node);
      if (c?.dispatchReceiverKind !== "implicitLambdaReceiver") return;
      if (!c.dispatchReceiver?.isSubtypeOf("com.example.Order") || c.symbol.name !== "cancel") return;
      ctx.report(node, "write order.cancel() explicitly");
    },
  },
};
```

Tier-1 equivalent of the receiver check (coarser: `implicit` also covers class `this`, hence `inside`):

```yaml
  - id: ImplicitCancel
    message: "qualify cancel()"
    match:
      kind: CALL_EXPRESSION
      call: { receiver: implicit, callee: com.example.Order.cancel }
      inside: { kind: LAMBDA_EXPRESSION }
```

```kotlin
enum class Role { ADMIN, MEMBER, GUEST }
enum class Color { RED, BLUE }
class Order { fun cancel() {}; fun selfCancel() = cancel() }    // implicitThis: not reported

fun label(r: Role) = when (r) { Role.ADMIN -> "a"; else -> "x" }  // else hides MEMBER, GUEST
fun full(r: Role) = when (r) { Role.ADMIN -> "a"; Role.MEMBER, Role.GUEST -> "b" }  // ok
fun color(c: Color) = when (c) { Color.RED -> 1; else -> 2 }    // other enum: ok
fun use(o: Order) {
    with(o) { cancel() }   // reported (receiver kind implicitLambdaReceiver; implicitReceiverSymbol.kind AnonymousFunction)
    o.cancel()             // ok
}
```

`c.symbol.containingClass` is the FQ string (`com.example.Order`); `c.fqName` is `com.example.Order.cancel`.

---

## 7. Two-phase cross-file uniqueness (`collect` + `finish`)

```js
// rules/UniqueEventType.js — object UserCreated : DomainEvent("user.created") is unique project-wide.
function emitEventType(node, ctx) {
  const s = node.supertypes.find((t) => t.isCall && t.shortName === "DomainEvent");
  const type = s?.arguments[0]?.expr?.stringValue;
  if (type != null) ctx.emit(type, { owner: node.name }, node);   // data: strict JSON only
}

export default {
  id: "UniqueEventType",
  collect: {
    OBJECT_DECLARATION: emitEventType,
    CLASS: emitEventType,
  },
  finish(index, ctx) {                  // runs even when nothing was emitted
    for (const key of index.keys()) {
      const [first, ...dups] = index.get(key);
      for (const e of dups) {
        ctx.reportAt(e, `event type "${key}" is already used by ${first.data.owner} (${first.file}:${first.line})`);
      }
    }
  },
};
```

```
orders/.../Orders.kt:  object OrderPlaced : DomainEvent("order.placed")
users/.../Events.kt:   object UserCreated : DomainEvent("user.created")
                       class LegacyOrderPlaced : DomainEvent("order.placed")
→ users/src/main/kotlin/com/example/users/Events.kt:5:1: event type "order.placed" is already used
  by OrderPlaced (orders/src/main/kotlin/com/example/orders/Orders.kt:19) [custom:UniqueEventType]
```

Order is deterministic (file path, then offset). Under `kestrel check` the index is per lint group.

---

## 8. Breaking-change detection (`--base-ref`)

```yaml
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true                         # also a new parameter of an existing function
      regex: '='
      not: { regex: '=\s*null$' }
      inside: { kind: CLASS, name: 'Api$' }
```

```js
// rules/RemovedParameterDefault.js
const hasDefault = (p) => p.children.some((c) => c.kind === "EQ");

export default {
  id: "RemovedParameterDefault",
  visit: {
    VALUE_PARAMETER(node, ctx) {
      const before = ctx.base?.find(node);       // null without --base-ref or for a new file
      if (before && hasDefault(before) && !hasDefault(node)) {
        ctx.report(node, `default removed from '${node.name}': callers that omit it break`);
      }
    },
  },
};
```

```kotlin
// base (HEAD)                              // working tree
class OrderApi {                            class OrderApi {
    fun search(q: String, limit: Int = 20)      fun search(q: String, limit: Int = 20)   // unchanged: ok
    fun find(id: Int = 0)                       fun find(id: Int)                        // default removed
}                                               fun list(page: Int = 1, size: Int? = null) // new: page reported
                                            }
```

```sh
kestrel lint --base-ref origin/main src/
kestrel check . --base-ref origin/main
./gradlew kestrelCheck -Pkestrel.baseRef=origin/main
```

Without `--base-ref` both rules report nothing (verified): make CI pass the flag, and fetch the
ref in shallow clones (`git fetch origin main --depth=1`), otherwise the run exits 2.

---

## Verify any recipe

```sh
cd fixture                                          # holds .kestrel/rules.yml, .kestrel/rules/ and src/
kestrel lint --base . src/                          # expect the listed findings, exit 1
git init -q && git add -A && git commit -qm before  # scratch repo, to see what the fixes change
kestrel lint --base . --auto-correct src/; git diff # exit 1 while unfixable findings remain
kestrel lint --base . --auto-correct src/           # second run: only non-fixable findings remain
kestrel check .                                     # typed recipes (1, 6), in a Gradle project
```
