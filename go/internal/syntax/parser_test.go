package syntax

import (
	"bytes"
	"fmt"
	"strings"
	"testing"
)

// checkTree: every non-root node lies inside its parent and is one of its children, and the
// leaves rebuild the text.
func checkTree(t *testing.T, src []byte, tr *Tree) {
	t.Helper()
	if got := tr.NodeText(RootNode); !bytes.Equal(got, src) {
		t.Fatalf("root text differs from the source (%d vs %d bytes)", len(got), len(src))
	}
	if tr.Parent(RootNode) != NoParent || tr.SubtreeEnd(RootNode) != NodeID(tr.Len()) {
		t.Fatalf("bad root")
	}
	var leaves bytes.Buffer
	for i := 1; i < tr.Len(); i++ {
		id := NodeID(i)
		par := tr.Parent(id)
		if !(par < id && id < tr.SubtreeEnd(par)) {
			t.Fatalf("node %d is not inside its parent %d", id, par)
		}
		if tr.IsLeaf(id) {
			leaves.Write(tr.NodeText(id))
		}
	}
	if !bytes.Equal(leaves.Bytes(), src) {
		t.Fatalf("leaves do not rebuild the source")
	}
}

func parseAndCheck(t *testing.T, src string) *Tree {
	t.Helper()
	tr := ParseFile([]byte(src))
	checkTree(t, []byte(src), tr)
	return tr
}

func TestSimpleTree(t *testing.T) {
	tr := parseAndCheck(t, "package a\n\nfun f(x: Int) = x + 1\n")
	dump := tr.DebugDump("a.kt")
	for _, want := range []string{"KtFile: a.kt", "FUNCTION\n", "BINARY_EXPRESSION", "PsiElement(IDENTIFIER)('x')", "INTEGER_CONSTANT"} {
		if !strings.Contains(dump, want) {
			t.Fatalf("dump lacks %q:\n%s", want, dump)
		}
	}
}

func TestErrorsHaveMessages(t *testing.T) {
	tr := parseAndCheck(t, "fun f( {")
	if !strings.Contains(tr.DebugDump("a.kt"), "PsiErrorElement:") {
		t.Fatal("no error element")
	}
}

// Deep nesting needs no special stack in Go (goroutine stacks grow); the cases of
// crates/ktrs_syntax/tests/deep_nesting.rs.
func TestDeepNesting(t *testing.T) {
	const n = 2000
	parseAndCheck(t, "fun f() = "+strings.Repeat("foo(a, { x -> if (x) {\n", n)+"1"+strings.Repeat("} })\n", n))
	parseAndCheck(t, "val x = "+strings.Repeat("(", n)+"1"+strings.Repeat(")", n))
	parseAndCheck(t, "val s = "+strings.Repeat("\"${", n)+"1"+strings.Repeat("}\"", n))
	parseAndCheck(t, "fun f() {\n"+strings.Repeat("foo({ x ->\n", n))
	parseAndCheck(t, "val x = "+strings.Repeat("a + ", 50_000)+"a")
	parseAndCheck(t, "val x = a"+strings.Repeat(".b(1)", 20_000))
}

// A block with more than 65535 nodes deep inside the file (the Rust tree's far side tables).
func TestHugeSubtrees(t *testing.T) {
	var b strings.Builder
	b.WriteString("class A {\n  fun f() {\n")
	for i := range 40_000 {
		fmt.Fprintf(&b, "    g(%d)\n", i)
	}
	b.WriteString("  }\n}\nfun h() = 1\n")
	parseAndCheck(t, b.String())
}

// A reused parser and tree allocate (almost) nothing once their buffers have grown.
func TestParseIntoReuse(t *testing.T) {
	src := []byte("package a\nimport b.c\nclass C(val x: Int) : B() {\n  fun f(y: List<String>) = y.map { it + \"$x\" }.filter { e -> e.isNotEmpty() }\n  val z get() = x?.let { 1 } ?: 2\n}\n")
	var p Parser
	var tr Tree
	p.ParseInto(&tr, src, EntryFile)
	if n := testing.AllocsPerRun(50, func() { p.ParseInto(&tr, src, EntryFile) }); n > 2 {
		t.Fatalf("ParseInto allocates %v times per run", n)
	}
}

func FuzzParse(f *testing.F) {
	for _, s := range []string{"", "fun f() = 1", "class A { fun f() { g({ x -> x }) } }", "val (a, b) = c", "@file:A package p",
		"fun f() = when (x) { is A -> 1; else -> 2 }", "\"${", "a?.b!!.c ?: d", "fun <T> T.f() where T : A {}", "{ -> }", "context(a: A) fun f()"} {
		f.Add([]byte(s))
	}
	f.Fuzz(func(t *testing.T, src []byte) {
		if !utf8Valid(src) {
			return // the CLI rejects non-UTF-8 sources before parsing
		}
		checkTree(t, src, ParseFile(src))
		checkTree(t, src, ParseScript(src))
	})
}
