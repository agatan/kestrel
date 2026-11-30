package oracle

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/lint"
)

// customRulesYAML are pattern rules over every matcher and type predicate (with the example
// rules of docs/examples), and the scripts below.
const customRulesYAML = `ruleSet: project
scripts: ['*.js', '*.ts']
rules:
  - id: NoNullableToString
    message: "$R can be null and Any?.toString() renders it as \"null\"; handle null explicitly"
    match:
      pattern: $R.toString()
      call: { callee: kotlin.toString }
  - id: NoTransactionInRepository
    message: "no transaction in a repository"
    match:
      call:
        callee: [org.jetbrains.exposed.*.transaction, org.jetbrains.exposed.*.newSuspendedTransaction]
      inside:
        any:
          - { kind: CLASS, name: Repository }
          - { kind: OBJECT_DECLARATION, name: Repository }
  - id: ListFirst
    message: "first() on $R"
    match:
      pattern: $R.first()
      call: { receiverType: { subtypeOf: kotlin.collections.List, nullable: false } }
  - id: JoinWithoutSeparator
    message: joinToString needs a separator
    match:
      call: { callee: kotlin.collections.joinToString, missingArgument: separator }
  - id: LiteralArgument
    message: "literal argument of $$$"
    match:
      call:
        callee: ['kotlin.text.*', 'kotlin.collections.*']
        arguments: { 0: { kind: INTEGER_CONSTANT } }
  - id: PlatformTypedLocal
    message: platform type
    match:
      kind: PROPERTY
      has: { kind: CALL_EXPRESSION, type: { platform: true } }
  - id: DeprecatedUse
    message: uses a deprecated declaration
    match:
      any:
        - { kind: CALL_EXPRESSION, annotatedWith: kotlin.Deprecated }
        - { kind: REFERENCE_EXPRESSION, annotatedWith: kotlin.Deprecated }
  - id: DeprecatedDeclaration
    message: deprecated declaration
    match: { kind: CLASS, annotatedWith: kotlin.Deprecated }
  - id: UnitCall
    message: "unit call $C"
    match:
      pattern: $C($$$ARGS)
      call: { returnType: { is: kotlin.Unit }, argumentCount: 2 }
  - id: StringPlus
    message: "string concatenation $A + $B"
    match:
      pattern: $A + $B
      where:
        $A: { type: { is: kotlin.String, nullable: false } }
  - id: NullableStringRef
    message: nullable string
    match: { kind: REFERENCE_EXPRESSION, type: { subtypeOf: kotlin.CharSequence, nullable: true, notSubtypeOf: kotlin.text.StringBuilder } }
  - id: CollectionCallOnNonCharSequence
    message: "collection call"
    match:
      call: { callee: 'kotlin.collections.*', receiverType: { notSubtypeOf: [kotlin.CharSequence, kotlin.collections.Map], platform: false } }
      not: { inside: { kind: LAMBDA_EXPRESSION } }
  - id: DataDto
    message: data class $N
    match: { kind: CLASS, modifier: data, name: 'Dto$|Data$|Info$' }
  - id: ThrowInsideCatch
    message: rethrow
    match:
      kind: THROW
      inside: { kind: CATCH }
      has: { kind: REFERENCE_EXPRESSION }
`

// semanticJS reports what the script API sees of calls, declarations and references.
const semanticJS = `
const sym = (s) => s && JSON.stringify([s.kind, s.name, s.fqName, s.id, s.containingClass, s.origin, s.visibility, s.modality, s.modifiers, s.isExtension]);
export default {
  id: "SemanticApi",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const c = ctx.semantic.call(node);
      if (!c) return;
      ctx.report(node, JSON.stringify([c.kind, c.fqName, c.implicitInvoke, String(c.returnType), String(c.dispatchReceiver), String(c.extensionReceiver),
        c.arguments.map((a) => [a.node.text, a.parameter]), c.typeArguments.map(String),
        c.symbol.parameters.map((p) => [p.name, String(p.type), p.hasDefaultValue, p.vararg]), sym(c.symbol)]));
    },
    PROPERTY(node, ctx) {
      const d = ctx.semantic.declaration(node);
      if (!d) return;
      const t = d.returnType;
      ctx.report(node, JSON.stringify([sym(d), t && [t.fqName, t.nullable, t.canBeNull, t.platform, String(t), t.arguments.map(String)], d.annotations, d.overridden.map((o) => o.fqName)]));
    },
    FUN(node, ctx) {
      const d = ctx.semantic.declaration(node);
      if (d) ctx.report(node, JSON.stringify([sym(d), String(d.returnType), d.annotations, d.overridden.map(sym)]));
    },
    CLASS(node, ctx) {
      const d = ctx.semantic.declaration(node);
      if (d) ctx.report(node, JSON.stringify([sym(d), d.annotations, d.hasAnnotation("kotlin.Deprecated")]));
    },
  },
};
`

// structureTS reads the syntax API (a TypeScript rule) and the compiler diagnostics.
const structureTS = `
interface Node { kind: string; text: string; parent: Node | null; children: Node[]; range: number[]; name: string | null; callee: Node | null; receiver: Node | null; selector: Node | null; arguments: Node[] }
type Ctx = { report(node: Node, message: string): void; options: any; semantic: any };
export default {
  id: "Structure",
  requiresTypes: true,
  visit: {
    DOT_QUALIFIED_EXPRESSION(node: Node, ctx: Ctx): void {
      const t = ctx.semantic.typeOf(node);
      ctx.report(node, ` + "`${node.receiver?.kind} ${node.selector?.kind} ${node.range} ${t} ${ctx.semantic.reference(node.selector)?.id}`" + `);
    },
    KT_FILE(file: Node, ctx: Ctx): void {
      const ds: string[] = [];
      const stack: Node[] = [file];
      while (stack.length) {
        const n = stack.pop() as Node;
        for (const d of ctx.semantic.diagnostics(n)) ds.push(` + "`${n.kind}:${d.factory}:${d.message}`" + `);
        stack.push(...n.children);
      }
      if (ds.length) ctx.report(file, ds.join(" | "));
    },
  },
};
`

// The custom rules (pattern rules with type predicates and scripts using the semantic API) on
// the typed snippets and the corpus, each file resolved on its own: identical reports.
func TestTypedCustomRulesMatchRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	rulesDir := filepath.Join(dir, "rules")
	if err := os.Mkdir(rulesDir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, text := range map[string]string{"ktrs-rules.yml": customRulesYAML, "semantic.js": semanticJS, "structure.ts": structureTS} {
		if err := os.WriteFile(filepath.Join(rulesDir, name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	// The built-in rules off: the reports are the custom rules'.
	var off strings.Builder
	var sets []string
	for _, p := range lint.Providers() {
		if !slices.Contains(sets, p.Meta.RuleSet) {
			sets = append(sets, p.Meta.RuleSet)
			off.WriteString(p.Meta.RuleSet + ":\n  active: false\n")
		}
	}
	snippets := t.TempDir()
	files := sampleBodies(writeTypedSnippets(t, repo, snippets), 7)
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	files = append(files, sampleBodies(c.Files, 97)...)
	compareTypedLint(t, oracle, dir, files, off.String(), filepath.Join(rulesDir, "ktrs-rules.yml"))
}
