package harness

import (
	"testing"

	"github.com/agatan/kestrel/internal/resolve/resolver"
)

// Calls tell how their dispatch and extension receivers are passed, and whose implicit `this`
// was used.
func TestScriptCallReceiverKinds(t *testing.T) {
	script := `export default {
  id: "Receivers",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) { report(node, ctx); },
    REFERENCE_EXPRESSION(node, ctx) { if (node.text === "v") report(node, ctx); },
  },
};
function report(node, ctx) {
  const c = ctx.semantic.call(node);
  if (!c) return;
  const o = c.implicitReceiverSymbol;
  ctx.report(node, c.symbol.name + " d=" + c.dispatchReceiverKind + " e=" + c.extensionReceiverKind +
    " this=" + (o ? o.kind + ":" + o.name : "-"));
}
`
	code := `package com.example

class Box(val v: Int) {
    fun get() = v
    fun Int.plusV() = this + v
    fun f() = 1.plusV()
    fun g() = with(3) { plusV() }
}
fun Box.twice() = get()
fun use(b: Box) {
    b.get()
    with(b) { get() }
    other()
}
fun other() {}`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{
		"4:17 Receivers v d=implicitThis e=none this=Class:Box",
		"5:30 Receivers v d=implicitThis e=none this=Class:Box",
		"6:17 Receivers plusV d=implicitThis e=explicit this=Class:Box",
		"7:15 Receivers with d=none e=none this=-",
		"7:25 Receivers plusV d=implicitThis e=implicitLambdaReceiver this=Class:Box",
		"9:19 Receivers get d=implicitThis e=none this=Function:twice",
		"11:7 Receivers get d=explicit e=none this=-",
		"12:5 Receivers with d=none e=none this=-",
		"12:15 Receivers get d=implicitLambdaReceiver e=none this=AnonymousFunction:<anonymous>",
		"13:5 Receivers other d=none e=none this=-",
	})
}

// The synthetic table DSL of the receiver tests: columns are members of table objects, queries
// take lambdas with a builder receiver.
const tableDSL = `package com.example.repo

open class Table(val name: String) {
    fun uuid(n: String): Column = Column(n)
    fun selectAll(): Query = Query()
}
class Column(val n: String) { infix fun eq(o: Any?): Op = Op() }
class Op
object Builder
class Query { fun where(f: Builder.() -> Op): Query = this }
class Join(val a: Table, val b: Table) { fun selectAll(): Query = Query() }
infix fun Table.innerJoin(o: Table): Join = Join(this, o)
object Items : Table("items")
val x = 1
`

// Tier 1: a column referenced through the implicit table receiver inside a query lambda is a
// finding; the explicitly qualified column is not.
func TestCustomRuleCallReceiver(t *testing.T) {
	rules := `
rules:
  - id: ImplicitColumn
    message: column through an implicit table receiver
    match:
      kind: REFERENCE_EXPRESSION
      call: { receiver: implicit, returnType: com.example.repo.Column }
      inside: { kind: LAMBDA_EXPRESSION }
  - id: ExplicitColumn
    message: qualified column
    match:
      kind: DOT_QUALIFIED_EXPRESSION
      call: { receiver: explicit, returnType: com.example.repo.Column }
  - id: NoReceiver
    message: no receiver
    match:
      kind: REFERENCE_EXPRESSION
      call: { receiver: none }
      inside: { kind: LAMBDA_EXPRESSION }
`
	code := tableDSL + `object Orders : Table("orders") {
    val id = uuid("id")
    fun open() = selectAll().where { id eq x }
}
fun q() = (Orders innerJoin Items).selectAll().where { Orders.id eq x }`
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"17:38 ImplicitColumn column through an implicit table receiver",
		"17:44 NoReceiver no receiver",
		"19:56 ExplicitColumn qualified column",
		"19:69 NoReceiver no receiver",
	})
}

// Class-like symbols expose their kind, flags, members, enum entries and sealed subclasses.
func TestScriptClassKindsAndMembers(t *testing.T) {
	script := `export default {
  id: "Classes",
  requiresTypes: true,
  visit: {
    CLASS(node, ctx) { report(node, ctx); },
    OBJECT_DECLARATION(node, ctx) { report(node, ctx); },
    ENUM_ENTRY(node, ctx) { report(node, ctx); },
  },
};
function report(node, ctx) {
  const s = ctx.semantic.declaration(node);
  if (!s) return;
  const flags = ["isData", "isValue", "isSealed", "isCompanion"].filter((f) => s[f]).join(",");
  const names = (xs) => xs.map((m) => m.kind + ":" + m.name).join(",");
  let msg = s.name + " " + s.classKind + " [" + flags + "] members=" + names(s.members());
  if (s.enumEntries.length) msg += " entries=" + s.enumEntries.join(",");
  if (s.sealedSubclasses.length) msg += " sealed=" + s.sealedSubclasses.map((c) => c.fqName).join(",");
  if (s.name === "Child") msg += " inherited=" + s.members({ inherited: true }).map((m) => m.name).filter((n) => n !== "equals" && n !== "hashCode" && n !== "toString").join(",");
  ctx.report(node, msg);
}
`
	code := `package com.example

enum class Role { ADMIN, MEMBER }
sealed interface Shape
data class Circle(val r: Double) : Shape
object Empty : Shape
sealed class Polygon : Shape
class Square(val side: Double) : Polygon()
@JvmInline value class Id(val raw: String)
annotation class Marker
interface Named { val name: String }
open class Base { fun base() = 1 }
class Child : Base() {
    val own = 2
    companion object { const val K = 1 }
}`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{
		"3:1 Classes Role enum [] members=Constructor:<init>,EnumEntry:ADMIN,EnumEntry:MEMBER,Function:values,Function:valueOf,Property:entries entries=ADMIN,MEMBER",
		"3:19 Classes ADMIN enumEntry [] members=",
		"3:26 Classes MEMBER enumEntry [] members=",
		"4:1 Classes Shape interface [isSealed] members= sealed=com.example.Circle,com.example.Empty,com.example.Polygon",
		"5:1 Classes Circle class [isData] members=Constructor:<init>,Property:r,Function:component1,Function:copy",
		"6:1 Classes Empty object [] members=Constructor:<init>",
		"7:1 Classes Polygon class [isSealed] members=Constructor:<init> sealed=com.example.Square",
		"8:1 Classes Square class [] members=Constructor:<init>,Property:side",
		"9:1 Classes Id class [isValue] members=Constructor:<init>,Property:raw",
		"10:1 Classes Marker annotation [] members=Constructor:<init>",
		"11:1 Classes Named interface [] members=Property:name",
		"12:1 Classes Base class [] members=Constructor:<init>,Function:base",
		"13:1 Classes Child class [] members=Constructor:<init>,Property:own,Object:Companion inherited=<init>,own,Companion,base",
		"15:5 Classes Companion object [isCompanion] members=Constructor:<init>,Property:K",
	})
}

// whenInfo enumerates the cases of enum, sealed and Boolean subjects; guarded branches cover
// nothing, and an else branch makes the when exhaustive without covering entries.
func TestScriptWhenInfo(t *testing.T) {
	script := `export default {
  id: "When",
  requiresTypes: true,
  visit: {
    WHEN(node, ctx) {
      const w = ctx.semantic.whenInfo(node);
      ctx.report(node, w.subjectKind + " " + (w.subjectType ? w.subjectType.toString() : "-") + " else=" + w.hasElse +
        " covered=" + w.coveredEntries.join(",") + " missing=" + w.missingEntries.join(",") + " exhaustive=" + w.exhaustive);
    },
    CALL_EXPRESSION(node, ctx) { if (ctx.semantic.whenInfo(node) !== null) ctx.report(node, "not a when"); },
  },
};
`
	code := `package com.example.auth

import com.example.auth.Role.MEMBER

enum class Role { ADMIN, MEMBER, UNKNOWN }
sealed interface Event
data class Login(val user: String) : Event
object Logout : Event
sealed class Failure : Event
class Timeout : Failure()
class Denied : Failure()

fun a(r: Role) = when (r) { Role.ADMIN -> 1; else -> 0 }
fun b(r: Role) = when (r) { Role.ADMIN -> 1; MEMBER -> 0; Role.UNKNOWN -> error("x") }
fun c(r: Role?) = when (r) { Role.ADMIN, (Role.MEMBER) -> 1; null -> 2; else -> 3 }
fun d(e: Event) = when (e) { is Login -> 1; Logout -> 2; is Timeout -> 3; is Denied -> 4 }
fun e(e: Event) = when (e) { is Login -> 1; is Failure -> 2; else -> 3 }
fun f(e: Event, ok: Boolean) = when (e) { is Login if ok -> 1; !is Logout -> 2; else -> 3 }
fun g(x: Boolean) = when (val y = !x) { true -> 1; false -> 0 }
fun h(n: Int) = when (n) { 1 -> 1; else -> 0 }
fun i(n: Int) = when { n > 0 -> 1; else -> 0 }
fun j(e: Event) = when (e) { is Event -> 1 }
fun k(e: Event?) { when (e) { is Login -> println() } }`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{
		"13:18 When enum com.example.auth.Role else=true covered=ADMIN missing=MEMBER,UNKNOWN exhaustive=true",
		"14:18 When enum com.example.auth.Role else=false covered=ADMIN,MEMBER,UNKNOWN missing= exhaustive=true",
		"15:19 When enum com.example.auth.Role? else=true covered=ADMIN,MEMBER,null missing=UNKNOWN exhaustive=true",
		"16:19 When sealed com.example.auth.Event else=false covered=com.example.auth.Login,com.example.auth.Logout,com.example.auth.Failure missing= exhaustive=true",
		"17:19 When sealed com.example.auth.Event else=true covered=com.example.auth.Login,com.example.auth.Failure missing=com.example.auth.Logout exhaustive=true",
		"18:32 When sealed com.example.auth.Event else=true covered= missing=com.example.auth.Login,com.example.auth.Logout,com.example.auth.Failure exhaustive=true",
		"19:21 When boolean kotlin.Boolean else=false covered=true,false missing= exhaustive=true",
		"20:17 When other kotlin.Int else=true covered= missing= exhaustive=true",
		"21:17 When other - else=true covered= missing= exhaustive=true",
		"22:19 When sealed com.example.auth.Event else=false covered=com.example.auth.Login,com.example.auth.Logout,com.example.auth.Failure missing= exhaustive=true",
		"23:20 When sealed com.example.auth.Event? else=false covered=com.example.auth.Login missing=com.example.auth.Logout,com.example.auth.Failure,null exhaustive=false",
	})
}

// Spec scenario: a when over an enum must not hide a sentinel entry in its else branch.
func TestScriptWhenElseHidesSentinel(t *testing.T) {
	script := `export default {
  id: "ElseHidesUnknown",
  requiresTypes: true,
  visit: {
    WHEN(node, ctx) {
      const w = ctx.semantic.whenInfo(node);
      if (w.subjectKind === "enum" && w.hasElse && w.missingEntries.includes("UNKNOWN")) {
        ctx.report(node, "UNKNOWN is absorbed by else");
      }
    },
  },
};
`
	code := `package com.example.auth

enum class Role { ADMIN, MEMBER, UNKNOWN }
fun f(r: Role) = when (r) { Role.ADMIN -> 1; else -> 0 }
fun g(r: Role) = when (r) { Role.ADMIN -> 1; Role.MEMBER -> 0; Role.UNKNOWN -> error("x") }`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{"4:18 ElseHidesUnknown UNKNOWN is absorbed by else"})
}

// Spec scenario: non-scalar parameters of API classes must be source classes named *Input;
// enums are exempt.
func TestScriptApiArgumentsAreInputs(t *testing.T) {
	script := `export default {
  id: "ApiInput",
  requiresTypes: true,
  visit: {
    FUN(node, ctx) {
      const f = ctx.semantic.declaration(node);
      if (!f || !f.containingClass) return;
      for (const p of f.parameters) {
        const c = p.type && p.type.classSymbol;
        if (!c || c.origin !== "Source" || c.classKind === "enum" || c.name.endsWith("Input")) continue;
        ctx.report(node, p.name + ": " + c.name + " is a source " + c.classKind + ", not *Input");
      }
    },
  },
};
`
	code := `package com.example.api

class Foo
class Filter
class FilterInput
enum class Kind { A, B }
class Search { fun find(filter: Filter): List<Foo> = TODO() }
class Search2 { fun find(filter: FilterInput, kind: Kind, limit: Int) = 1 }`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{"7:16 ApiInput filter: Filter is a source class, not *Input"})
}

const whenInfoScript = `export default {
  id: "When",
  requiresTypes: true,
  visit: {
    WHEN(node, ctx) {
      const w = ctx.semantic.whenInfo(node);
      ctx.report(node, "covered=" + w.coveredEntries.join(",") + " missing=" + w.missingEntries.join(",") + " exhaustive=" + w.exhaustive);
    },
  },
};
`

// A nullable object-typed value may be null: comparing with it covers neither the object nor
// null.
func TestScriptWhenInfoNullableObjectValue(t *testing.T) {
	code := `package com.example

sealed interface State
object Idle : State
object Busy : State
fun f(s: State, maybe: Idle?, sure: Idle) = when (s) { maybe -> 1; Busy -> 2; else -> 3 }
fun g(s: State, sure: Idle) = when (s) { sure -> 1; Busy -> 2 }`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", whenInfoScript, code), []string{
		"6:45 When covered=com.example.Busy missing=com.example.Idle exhaustive=true",
		"7:31 When covered=com.example.Idle,com.example.Busy missing= exhaustive=true",
	})
}

// A sealed Java class that is not abstract has instances of its own: its subclasses do not
// exhaust it, `is` of the class itself does. An abstract one is exhausted by its subclasses.
func TestScriptWhenInfoNonAbstractSealedJavaClass(t *testing.T) {
	java := []resolver.MemoryFile{
		{Name: "com/example/j/Shape.java", Text: "package com.example.j;\npublic sealed class Shape permits Circle, Polygon {}\n"},
		{Name: "com/example/j/Circle.java", Text: "package com.example.j;\npublic final class Circle extends Shape {}\n"},
		{Name: "com/example/j/Polygon.java", Text: "package com.example.j;\npublic sealed class Polygon extends Shape permits Square {}\n"},
		{Name: "com/example/j/Square.java", Text: "package com.example.j;\npublic final class Square extends Polygon {}\n"},
		{Name: "com/example/j/Node.java", Text: "package com.example.j;\npublic abstract sealed class Node permits Leaf {}\n"},
		{Name: "com/example/j/Leaf.java", Text: "package com.example.j;\npublic final class Leaf extends Node {}\n"},
	}
	code := `package com.example

import com.example.j.*

fun a(s: Shape) = when (s) { is Circle -> 1; is Square -> 2; else -> 3 }
fun b(s: Shape) = when (s) { is Circle -> 1; is Polygon -> 2; else -> 3 }
fun c(n: Node) = when (n) { is Leaf -> 1 }`
	assertLines(t, lintTypedWith(t, "scripts: ['rule.js']\n", whenInfoScript, code, java), []string{
		"5:19 When covered=com.example.j.Circle missing=com.example.j.Shape,com.example.j.Polygon exhaustive=true",
		"6:19 When covered=com.example.j.Circle,com.example.j.Polygon missing=com.example.j.Shape exhaustive=true",
		"7:18 When covered=com.example.j.Leaf missing= exhaustive=true",
	})
}

// An enum implementing a sealed interface is covered by all of its entries or by `is` of it.
func TestScriptWhenInfoEnumInSealedHierarchy(t *testing.T) {
	code := `package com.example

sealed interface Token
enum class Op : Token { PLUS, MINUS }
enum class Other { PLUS, MINUS }
data class Num(val v: Int) : Token
fun a(t: Token) = when (t) { Op.PLUS -> 1; Op.MINUS -> 2; is Num -> 3 }
fun b(t: Token) = when (t) { is Op -> 1; is Num -> 3 }
fun c(t: Token) = when (t) { Op.PLUS -> 1; is Num -> 3; else -> 4 }
fun d(t: Token, o: Other) = when (t) { Op.PLUS -> when (o) { Other.MINUS -> 1; else -> 2 }; is Num -> 3; else -> 4 }`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", whenInfoScript, code), []string{
		"7:19 When covered=com.example.Op,com.example.Num missing= exhaustive=true",
		"8:19 When covered=com.example.Op,com.example.Num missing= exhaustive=true",
		"9:19 When covered=com.example.Num missing=com.example.Op exhaustive=true",
		"10:29 When covered=com.example.Num missing=com.example.Op exhaustive=true",
		"10:51 When covered=MINUS missing=PLUS exhaustive=true",
	})
}
