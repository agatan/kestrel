package harness

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	rsem "github.com/agatan/kestrel/internal/resolve/semantic"
)

// lintTyped resolves code (file Test.kt) against kotlin-stdlib and the JDK and lints it with the
// custom rules of rulesYAML (type resolution), as `kestrel check` lints a detekt task with a
// classpath. script is written next to the rules file as rule.js. The findings are rendered
// "line:column rule message", in source order.
func lintTyped(t *testing.T, rulesYAML, script, code string) []string {
	t.Helper()
	return lintTypedWith(t, rulesYAML, script, code, nil)
}

// lintTypedWith is lintTyped with more source files (Kotlin or Java) in the module; only
// Test.kt is linted.
func lintTypedWith(t *testing.T, rulesYAML, script, code string, more []resolver.MemoryFile) []string {
	t.Helper()
	return lintTypedSelecting(t, lint.BuiltinRules{}, rulesYAML, script, code, more)
}

// lintTypedSelecting is lintTypedWith with the built-in rules of builtin next to the custom
// rules, on detekt's default config.
func lintTypedSelecting(t *testing.T, builtin lint.BuiltinRules, rulesYAML, script, code string, more []resolver.MemoryFile) []string {
	t.Helper()
	jars, jdk := KotlinLibraryJars(), jdkImage()
	if len(jars) == 0 || jdk == "" {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal("typed custom rules need kotlin-stdlib 2.4.21 in the Gradle cache and a JDK (JAVA_HOME)")
		}
		t.Skip("no kotlin-stdlib 2.4.21 in the Gradle cache or no JDK (JAVA_HOME)")
	}
	dir := t.TempDir()
	for name, text := range map[string]string{"kestrel-rules.yml": rulesYAML, "rule.js": script} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	rules, err := lint.LoadCustomRules(filepath.Join(dir, "kestrel-rules.yml"))
	if err != nil {
		t.Fatal(err)
	}
	config, err := lint.ParseConfig("")
	if err != nil {
		t.Fatal(err)
	}
	providers, err := builtin.Filter(lint.Providers())
	if err != nil {
		t.Fatal(err)
	}
	if !builtin.None() {
		config = lint.EffectiveConfig(nil, true, lint.Providers())
	}
	engine, err := lint.NewEngineWithTypes(providers, config, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := engine.AddCustomRules(rules, config); err != nil {
		t.Fatal(err)
	}
	m := resolver.MemoryModule{Name: "main", Files: append([]resolver.MemoryFile{{Name: "Test.kt", Text: code}}, more...), Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, []string{jars[0], jdk}, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		t.Fatal(err)
	}
	resolver.RunHeaderPhases(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	if r := body.Run(phase, true); len(r.Failures) > 0 {
		t.Fatalf("body resolution: %v", r.Failures[0].Value)
	}
	file := p.Resolver.Sessions[0].Sources.Files[0].Id
	tree := p.Trees[file.Idx()]
	issues, err := engine.LintWithSemantic("/project/src/Test.kt", tree, rsem.New(phase, file, tree, nil))
	if err != nil {
		t.Fatal(err)
	}
	slices.SortStableFunc(issues, func(a, b lint.Issue) int {
		if a.Start != b.Start {
			return int(a.Start) - int(b.Start)
		}
		return strings.Compare(a.Rule, b.Rule)
	})
	out := []string{}
	for _, i := range issues {
		out = append(out, fmt.Sprintf("%d:%d %s %s", i.Line, i.Column, i.Rule, i.Message))
	}
	return out
}

func assertLines(t *testing.T, got, want []string) {
	t.Helper()
	if !slices.Equal(got, want) {
		t.Errorf("findings:\n got  %q\n want %q", got, want)
	}
}

func TestCustomRuleResolvedCalleeIndependentOfSpelling(t *testing.T) {
	rules := `
rules:
  - id: NoLocalDateNow
    message: "use now(clock)"
    match:
      call:
        callee: [java.time.LocalDate.now, java.time.Instant.now]
        argumentCount: 0
`
	code := "import java.time.LocalDate as Day\nimport java.time.Clock\nobject X { fun now() = 1 }\nfun f(c: Clock) {\n    Day.now()\n    java.time.Instant.now()\n    Day.now(c)\n    X.now()\n}"
	assertLines(t, lintTyped(t, rules, "", code), []string{"5:9 NoLocalDateNow use now(clock)", "6:23 NoLocalDateNow use now(clock)"})
}

func TestCustomRuleReceiverArgumentAndMissingArgumentPredicates(t *testing.T) {
	rules := `
rules:
  - id: SubstringOnLists
    message: "first() on $R"
    match:
      pattern: $R.first()
      call: { receiverType: { subtypeOf: kotlin.collections.List, nullable: false } }
  - id: JoinWithoutSeparator
    message: joinToString needs an explicit separator
    match:
      call: { callee: kotlin.collections.joinToString, missingArgument: separator }
  - id: RepeatWithLiteral
    message: literal count
    match:
      call:
        callee: kotlin.text.repeat
        arguments: { n: { kind: INTEGER_CONSTANT } }
`
	code := "fun f(l: List<Int>, s: Set<Int>, m: List<Int>?) {\n    l.first()\n    s.first()\n    m?.first()\n    l.joinToString()\n    l.joinToString(separator = \";\")\n    \"a\".repeat(3)\n    \"a\".repeat(l.size)\n}"
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"2:5 SubstringOnLists first() on l",
		"5:7 JoinWithoutSeparator joinToString needs an explicit separator",
		"7:9 RepeatWithLiteral literal count",
	})
}

func TestCustomRuleExpressionTypesAndAnnotations(t *testing.T) {
	rules := `
rules:
  - id: PlatformTypedLocal
    message: "platform type"
    match:
      kind: PROPERTY
      has: { kind: CALL_EXPRESSION, type: { platform: true } }
  - id: DeprecatedUse
    message: "uses a deprecated function"
    match:
      kind: CALL_EXPRESSION
      annotatedWith: kotlin.Deprecated
`
	code := "@Deprecated(\"old\") fun old() = 1\nfun f() {\n    val p = System.getProperty(\"x\")\n    val q: String = \"\"\n    old()\n}"
	assertLines(t, lintTyped(t, rules, "", code), []string{"3:5 PlatformTypedLocal platform type", "5:5 DeprecatedUse uses a deprecated function"})
}

// exampleRules are the worked examples of docs/CUSTOM_RULES.md.
func exampleRules(t *testing.T) string {
	t.Helper()
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	text, err := os.ReadFile(filepath.Join(repo, "docs/examples/kestrel-rules.yml"))
	if err != nil {
		t.Fatal(err)
	}
	return string(text)
}

func TestExampleNoNullableToString(t *testing.T) {
	code := "fun f(a: Any?, s: String, n: Int?) {\n    a.toString()\n    s.toString()\n    n?.toString()\n    n.toString()\n}"
	assertLines(t, lintTyped(t, exampleRules(t), "", code), []string{
		`2:5 NoNullableToString a can be null and Any?.toString() renders it as "null"; handle null explicitly`,
		`5:5 NoNullableToString n can be null and Any?.toString() renders it as "null"; handle null explicitly`,
	})
}

func TestExampleNoTransactionInRepository(t *testing.T) {
	// Stand-in for Exposed's `transaction` (same FQ name; the test classpath has no Exposed).
	code := `package org.jetbrains.exposed.v1.jdbc.transactions

fun <T> transaction(statement: () -> T): T = statement()

class UserRepository {
    fun save() = transaction { 1 }
    fun nested() = listOf(1).map { transaction { it } }
}
object AuditRepository {
    fun log() = transaction { 2 }
}
class UserService {
    fun register() = transaction { 3 }
}
fun topLevel() = transaction { 4 }`
	const message = "Do not open an Exposed transaction in a repository; let the caller own the transaction"
	assertLines(t, lintTyped(t, exampleRules(t), "", code), []string{
		"6:18 NoTransactionInRepository " + message,
		"7:36 NoTransactionInRepository " + message,
		"10:17 NoTransactionInRepository " + message,
	})
}

// The NowWithoutClock script of docs/EXTENSIBILITY.md.
func TestExtensibilityNowWithoutClockExample(t *testing.T) {
	script := `const CLOCK_AWARE = ["java.time.LocalDate", "java.time.LocalDateTime", "java.time.Instant"];
export default {
  id: "NowWithoutClock",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || call.symbol.name !== "now" || !CLOCK_AWARE.includes(call.symbol.containingClass)) return;
      if (!call.symbol.parameters.some((p) => p.type.isSubtypeOf("java.time.Clock"))) {
        ctx.report(node, ` + "`${call.symbol.fqName}() reads the system clock; pass a java.time.Clock.`" + `);
      }
    },
  },
};
`
	code := "import java.time.LocalDate as Day\nimport java.time.Clock\nobject X { fun now() = 1 }\nfun f(c: Clock) {\n    Day.now()\n    java.time.Instant.now()\n    Day.now(c)\n    X.now()\n}"
	assertLines(t, lintTyped(t, "ruleSet: project\nscripts: ['rule.js']\n", script, code), []string{
		"5:9 NowWithoutClock java.time.LocalDate.now() reads the system clock; pass a java.time.Clock.",
		"6:23 NowWithoutClock java.time.Instant.now() reads the system clock; pass a java.time.Clock.",
	})
}

// Class declarations match type predicates by their declared class: the class itself and its
// direct and transitive superclasses and interfaces.
func TestCustomRuleClassSubtypeOf(t *testing.T) {
	rules := `
rules:
  - id: NoIoInRepository
    message: no io in a repository
    match:
      call: { callee: com.example.io }
      inside: { kind: CLASS, subtypeOf: com.example.BaseRepository }
  - id: PlainRepository
    message: Repository without BaseRepository
    match:
      kind: CLASS
      subtypeOf: com.example.Repository
      notSubtypeOf: com.example.BaseRepository
  - id: ExactlyBase
    message: the base class
    match: { kind: CLASS, type: { is: com.example.BaseRepository } }
  - id: RepositoryObject
    message: repository object
    match: { kind: OBJECT_DECLARATION, type: com.example.Repository }
`
	code := `package com.example

interface Repository
abstract class BaseRepository : Repository
class UserRepository : BaseRepository() {
    fun load() = io()
}
open class CachedRepository : BaseRepository()
class CachedUserRepository : CachedRepository() {
    fun load() = io()
}
class AuditLog : Repository {
    fun write() = io()
}
class Service {
    fun run() = io()
}
object Registry : Repository
fun io() = 1`
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"3:1 PlainRepository Repository without BaseRepository",
		"4:1 ExactlyBase the base class",
		"6:18 NoIoInRepository no io in a repository",
		"10:18 NoIoInRepository no io in a repository",
		"12:1 PlainRepository Repository without BaseRepository",
		"18:1 RepositoryObject repository object",
	})
}

// callee matches the overridden declarations too (transitively), not same-named members of
// unrelated classes.
func TestCustomRuleCalleeThroughOverrides(t *testing.T) {
	rules := `
rules:
  - id: NoTransaction
    message: transaction
    match:
      call: { callee: com.example.TransactionalDb.transaction }
`
	code := `package com.example

interface TransactionalDb { fun <T> transaction(block: () -> T): T }
abstract class AbstractDb : TransactionalDb
class PostgresDb : AbstractDb() { override fun <T> transaction(block: () -> T): T = block() }
class DirectDb : TransactionalDb { override fun <T> transaction(block: () -> T): T = block() }
open class BaseDb : TransactionalDb { override fun <T> transaction(block: () -> T): T = block() }
class InheritingDb : BaseDb()
class Unrelated { fun <T> transaction(block: () -> T): T = block() }
fun f(p: PostgresDb, d: DirectDb, c: InheritingDb, u: Unrelated, i: TransactionalDb) {
    p.transaction { 1 }
    d.transaction { 2 }
    c.transaction { 3 }
    u.transaction { 4 }
    i.transaction { 5 }
}`
	assertLines(t, lintTyped(t, rules, "", code), []string{
		"11:7 NoTransaction transaction",
		"12:7 NoTransaction transaction",
		"13:7 NoTransaction transaction",
		"15:7 NoTransaction transaction",
	})
}

// Script symbols expose supertypes, isSubtypeOf and the transitive overridden declarations.
func TestScriptClassSupertypesAndOverrides(t *testing.T) {
	script := `export default {
  id: "Hierarchy",
  requiresTypes: true,
  visit: {
    CLASS(node, ctx) {
      const s = ctx.semantic.declaration(node);
      const sup = s.supertypes.map((t) => t.fqName).join(",");
      ctx.report(node, s.name + " [" + sup + "] repo=" + s.isSubtypeOf("com.example.Repository"));
    },
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || call.symbol.name !== "load") return;
      const names = (xs) => xs.map((x) => x.fqName).join(",");
      ctx.report(node, "direct=" + names(call.symbol.overridden) + " all=" + names(call.symbol.allOverridden) +
        " fn=" + call.symbol.isSubtypeOf("com.example.Repository") + " fnSup=" + call.symbol.supertypes.length);
    },
  },
};
`
	code := `package com.example

interface Repository { fun load(): Int }
abstract class BaseRepository : Repository
open class UserRepository : BaseRepository() { override fun load() = 1 }
class CachedRepository : UserRepository(), Comparable<CachedRepository> {
    override fun load() = 2
    override fun compareTo(other: CachedRepository) = 0
}
class Plain
fun f(c: CachedRepository) = c.load()`
	assertLines(t, lintTyped(t, "scripts: ['rule.js']\n", script, code), []string{
		"3:1 Hierarchy Repository [kotlin.Any] repo=true",
		"4:1 Hierarchy BaseRepository [com.example.Repository] repo=true",
		"5:1 Hierarchy UserRepository [com.example.BaseRepository] repo=true",
		"6:1 Hierarchy CachedRepository [com.example.UserRepository,kotlin.Comparable] repo=true",
		"10:1 Hierarchy Plain [kotlin.Any] repo=false",
		"11:32 Hierarchy direct=com.example.UserRepository.load all=com.example.UserRepository.load,com.example.Repository.load fn=false fnSup=0",
	})
}
