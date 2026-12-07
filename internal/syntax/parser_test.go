package syntax

import (
	"bytes"
	"errors"
	"fmt"
	"strings"
	"syscall"
	"testing"
	"time"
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
	tr, err := ParseFile([]byte(src))
	if err != nil {
		t.Fatal(err)
	}
	checkTree(t, []byte(src), tr)
	return tr
}

func TestSimpleTree(t *testing.T) {
	tr := parseAndCheck(t, "package a\n\nfun f(x: Int) = x + 1\n")
	dump := tr.DebugDump("a.kt")
	for _, want := range []string{"KtFile: a.kt", "  FUN\n", "BINARY_EXPRESSION", "PsiElement(IDENTIFIER)('x')", "INTEGER_CONSTANT"} {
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
// crates/kestrel_syntax/tests/deep_nesting.rs.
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
	if err := p.ParseInto(&tr, src, EntryFile); err != nil {
		t.Fatal(err)
	}
	if n := testing.AllocsPerRun(50, func() { _ = p.ParseInto(&tr, src, EntryFile) }); n > 2 {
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
		for _, parse := range []func([]byte) (*Tree, error){ParseFile, ParseScript} {
			tr, err := parse(src)
			if errors.Is(err, ErrNestingTooDeep) {
				continue
			}
			if err != nil {
				t.Fatal(err)
			}
			checkTree(t, src, tr)
		}
	})
}

// Inputs nested beyond MaxNesting return ErrNestingTooDeep instead of exhausting the stack, for
// every recursive shape of the grammar; inputs within the limit parse.
func TestNestingLimit(t *testing.T) {
	over := MaxNesting + 10
	shapes := map[string]string{
		"parentheses":     "val x = " + strings.Repeat("(", over) + "1" + strings.Repeat(")", over),
		"prefix":          "val x = " + strings.Repeat("- ", over) + "1",
		"lambdas and ifs": "fun f() = " + strings.Repeat("foo(a, { x -> if (x) {\n", over) + "1" + strings.Repeat("} })\n", over),
		"templates":       "val s = " + strings.Repeat("\"${", over) + "1" + strings.Repeat("}\"", over),
		"type arguments":  "val x: " + strings.Repeat("A<", over) + "B" + strings.Repeat(">", over) + " = 1",
		"classes":         strings.Repeat("class A {\n", over) + strings.Repeat("}\n", over),
		"local functions": "fun f() {\n" + strings.Repeat("fun g() {\n", over) + strings.Repeat("}\n", over) + "}\n",
		"unclosed":        "fun f() {\n" + strings.Repeat("foo({ x ->\n", over),
	}
	for name, src := range shapes {
		start := time.Now()
		if _, err := ParseFile([]byte(src)); !errors.Is(err, ErrNestingTooDeep) {
			t.Errorf("%s: got %v, want ErrNestingTooDeep", name, err)
		}
		t.Logf("%s: %v", name, time.Since(start))
	}
	// Within the limit (the deepest shape of deep_nesting.rs, ten times deeper).
	parseAndCheck(t, "val x = "+strings.Repeat("(", 20_000)+"1"+strings.Repeat(")", 20_000))
	parseAndCheck(t, "fun f() = "+strings.Repeat("foo(a, { x -> if (x) {\n", 5_000)+"1"+strings.Repeat("} })\n", 5_000))
	// A parser that hit the limit parses the next file normally.
	var p Parser
	var tr Tree
	if err := p.ParseInto(&tr, []byte(shapes["prefix"]), EntryFile); !errors.Is(err, ErrNestingTooDeep) {
		t.Fatal(err)
	}
	if err := p.ParseInto(&tr, []byte("val x = -1"), EntryFile); err != nil || tr.ErrorCount() != 0 {
		t.Fatalf("after the limit: %v, %d errors", err, tr.ErrorCount())
	}
}

// Sources longer than MaxSourceLen are rejected before anything reads them.
func TestSourceTooLarge(t *testing.T) {
	// An untouched anonymous mapping: only its length is checked, so no page is ever committed
	// (a slice over a smaller Go object trips checkptr under -race).
	huge, err := syscall.Mmap(-1, 0, MaxSourceLen+1, syscall.PROT_READ, syscall.MAP_ANON|syscall.MAP_PRIVATE)
	if err != nil {
		t.Fatalf("mmap: %v", err)
	}
	t.Cleanup(func() {
		if err := syscall.Munmap(huge); err != nil {
			t.Errorf("munmap: %v", err)
		}
	})
	if _, err := Tokenize(huge); !errors.Is(err, ErrSourceTooLarge) {
		t.Fatalf("Tokenize: %v", err)
	}
	var p Parser
	var tr Tree
	if err := p.ParseInto(&tr, huge, EntryFile); !errors.Is(err, ErrSourceTooLarge) {
		t.Fatalf("ParseInto: %v", err)
	}
}

// Trees parsed into different Tree values by one Parser are independent of each other.
func TestTreesOutliveTheirParser(t *testing.T) {
	var p Parser
	var t1, t2 Tree
	a, b := []byte("fun a() = 1\n"), []byte("class B { val x = \"$y\" }\n")
	if err := p.ParseInto(&t1, a, EntryFile); err != nil {
		t.Fatal(err)
	}
	want := t1.DebugDump("a.kt")
	if err := p.ParseInto(&t2, b, EntryFile); err != nil {
		t.Fatal(err)
	}
	if got := t1.DebugDump("a.kt"); got != want {
		t.Fatalf("parsing b changed the tree of a:\n%s", got)
	}
	checkTree(t, a, &t1)
	checkTree(t, b, &t2)
}
