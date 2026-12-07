package harness

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

// returnType/parameterType/propertyType: a regex matches the written type; type predicates
// match the declared or inferred type.
func TestCustomRuleDeclaredAndInferredTypes(t *testing.T) {
	rules := `
rules:
  - id: MutationReturnsBoolean
    message: mutations return the changed entity, not Boolean
    match:
      returnType: { is: kotlin.Boolean }
      inside: { kind: CLASS, name: 'Mutation$' }
  - id: WrittenBoolean
    message: written Boolean
    match: { kind: FUN, returnType: Boolean }
  - id: NullableIntProperty
    message: nullable Int
    match: { propertyType: { subtypeOf: kotlin.Int, nullable: true } }
  - id: ListParameter
    message: list parameter
    match: { parameterType: { subtypeOf: kotlin.collections.List } }
`
	code := `package com.example.api

class CreateOrderInput(val ids: List<String>, val note: Int? = null)
class Order
class OrderMutation {
    fun cancelOrder(id: String): Boolean = true
    fun cancelOrder2(id: String) = true
    fun createOrder(input: CreateOrderInput): Order = TODO()
    val canCancel get() = false
}
val count = if (System.nanoTime() > 0) 1 else null`
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"3:24 ListParameter list parameter",
		"3:47 NullableIntProperty nullable Int",
		"6:5 MutationReturnsBoolean mutations return the changed entity, not Boolean",
		"6:5 WrittenBoolean written Boolean",
		"7:5 MutationReturnsBoolean mutations return the changed entity, not Boolean",
		"9:19 MutationReturnsBoolean mutations return the changed entity, not Boolean",
		"11:1 NullableIntProperty nullable Int",
	})
}

// The synthetic input-class and ambiguous-signature rules run the same with types.
func TestCustomRuleDefaultsAndPositionalArguments(t *testing.T) {
	rules := `
rules:
  - id: InputDefaultsToNull
    message: input properties default to null
    match:
      kind: VALUE_PARAMETER
      directlyInside: { kind: CLASS, name: 'Input$' }
      defaultValue: { not: { pattern: 'null' } }
  - id: NamedSwitchArguments
    message: name the arguments of Switch.of
    match:
      call: { callee: com.example.api.Switch.of }
      argument: { named: false }
`
	code := `package com.example.api

enum class Foo { A, B, C }
object Switch { fun of(whenTrue: Foo, whenFalse: Foo, otherwise: Foo) = 0 }
data class SearchInput(val q: String? = null, val limit: Int = 20)
val rule = Switch.of(Foo.A, Foo.B, Foo.C)
val ok = Switch.of(whenTrue = Foo.A, whenFalse = Foo.B, otherwise = Foo.C)`
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"5:47 InputDefaultsToNull input properties default to null",
		"6:19 NamedSwitchArguments name the arguments of Switch.of",
	})
}

// With types, the lambda of a loop function counts only when the function resolves to the
// standard library.
func TestCustomRuleInsideLoopResolvesLoopFunctions(t *testing.T) {
	rules := `
rules:
  - id: InsertInLoop
    message: batch the inserts
    match:
      call: { callee: com.example.repo.Items.insert }
      insideLoop: true
`
	code := `package com.example.repo

class Row
object Items { fun insert(r: Any) = 1 }
class Batch { fun forEach(f: (Row) -> Unit) = f(Row()) }
fun saveAll(rows: List<Row>) = rows.forEach { Items.insert(it) }
fun saveSeq(rows: Sequence<Row>) = rows.map { Items.insert(it) }.toList()
fun saveMap(rows: Map<String, Row>) = rows.forEach { (_, r) -> Items.insert(r) }
fun times() = repeat(3) { Items.insert(it) }
fun batch(b: Batch) = b.forEach { Items.insert(it) }
fun once(r: Row) = Items.insert(r)`
	const msg = "InsertInLoop batch the inserts"
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"6:53 " + msg,
		"7:53 " + msg,
		"8:70 " + msg,
		"9:33 " + msg,
	})
}

// Regexes RE2 cannot compile fail the load with the construct and the alternative.
func TestCustomRuleRegexDialectLoadError(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "kestrel-rules.yml")
	if err := os.WriteFile(path, []byte("rules:\n  - id: A\n    message: m\n    match: { kind: FUN, regex: 'foo(?!bar)' }\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, err := lint.LoadCustomRules(path)
	if err == nil {
		t.Fatal("lookahead loaded")
	}
	for _, want := range []string{"rule `A`", "lookahead is not supported (RE2", "`not:`", "Tier-2"} {
		if !strings.Contains(err.Error(), want) {
			t.Errorf("%v: want %q", err, want)
		}
	}
}
