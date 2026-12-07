package syntax

import (
	"bytes"
	"testing"
	"time"
)

type tok struct {
	kind Kind
	text string
}

func lex(s string) []tok {
	t, err := Tokenize([]byte(s))
	if err != nil {
		panic(err)
	}
	out := make([]tok, t.Len())
	for i := range out {
		a, b := t.Range(i)
		out[i] = tok{t.Kinds[i], s[a:b]}
	}
	return out
}

func expectTokens(t *testing.T, src string, want ...tok) {
	t.Helper()
	got := lex(src)
	if len(got) != len(want) {
		t.Fatalf("%q: got %v, want %v", src, got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("%q: token %d: got %v, want %v (all: %v)", src, i, got[i], want[i], got)
		}
	}
}

func expectFirst(t *testing.T, src string, idx int, want tok) {
	t.Helper()
	if got := lex(src); idx >= len(got) || got[idx] != want {
		t.Fatalf("%q: token %d: got %v, want %v", src, idx, got, want)
	}
}

// The cases of crates/kestrel_syntax/src/lexer.rs tests.
func TestBasic(t *testing.T) {
	expectTokens(t, "val x = 1..2",
		tok{VAL_KEYWORD, "val"}, tok{WHITE_SPACE, " "}, tok{IDENTIFIER, "x"}, tok{WHITE_SPACE, " "},
		tok{EQ, "="}, tok{WHITE_SPACE, " "}, tok{INTEGER_LITERAL, "1"}, tok{RANGE, ".."}, tok{INTEGER_LITERAL, "2"})
	expectFirst(t, "1.5f", 0, tok{FLOAT_LITERAL, "1.5f"})
	expectFirst(t, ".5", 0, tok{FLOAT_LITERAL, ".5"})
	expectFirst(t, "1e10", 0, tok{FLOAT_LITERAL, "1e10"})
	expectFirst(t, "0xFFuL", 0, tok{INTEGER_LITERAL, "0xFFuL"})
	expectFirst(t, "1.foo", 0, tok{INTEGER_LITERAL, "1"})
	expectFirst(t, "x!in y", 1, tok{NOT_IN, "!in"})
	expectFirst(t, "x!inner", 1, tok{EXCL, "!"})
	expectFirst(t, "x as? y", 2, tok{AS_SAFE, "as?"})
}

func TestStrings(t *testing.T) {
	expectTokens(t, "\"a$b${c}\"",
		tok{OPEN_QUOTE, "\""}, tok{REGULAR_STRING_PART, "a"}, tok{SHORT_TEMPLATE_ENTRY_START, "$"},
		tok{IDENTIFIER, "b"}, tok{LONG_TEMPLATE_ENTRY_START, "${"}, tok{IDENTIFIER, "c"},
		tok{LONG_TEMPLATE_ENTRY_END, "}"}, tok{CLOSING_QUOTE, "\""})
	expectTokens(t, "\"\"\"a\"\"\"\"",
		tok{OPEN_QUOTE, "\"\"\""}, tok{REGULAR_STRING_PART, "a"}, tok{REGULAR_STRING_PART, "\""}, tok{CLOSING_QUOTE, "\"\"\""})
	expectTokens(t, "$$\"$a$$b\"",
		tok{INTERPOLATION_PREFIX, "$$"}, tok{OPEN_QUOTE, "\""}, tok{REGULAR_STRING_PART, "$"},
		tok{REGULAR_STRING_PART, "a"}, tok{SHORT_TEMPLATE_ENTRY_START, "$$"}, tok{IDENTIFIER, "b"}, tok{CLOSING_QUOTE, "\""})
	expectFirst(t, "\"a\nb", 2, tok{DANGLING_NEWLINE, ""})
	expectFirst(t, "\"a\nb", 3, tok{WHITE_SPACE, "\n"})
}

func TestComments(t *testing.T) {
	expectFirst(t, "/* a /* b */ c */x", 0, tok{BLOCK_COMMENT, "/* a /* b */ c */"})
	expectFirst(t, "/** doc */", 0, tok{DOC_COMMENT, "/** doc */"})
	expectFirst(t, "/**/", 0, tok{BLOCK_COMMENT, "/**/"})
	expectFirst(t, "/* open", 0, tok{BLOCK_COMMENT, "/* open"})
}

func TestUnicodeIdentifiers(t *testing.T) {
	expectTokens(t, "val π2 = ℕ", tok{VAL_KEYWORD, "val"}, tok{WHITE_SPACE, " "}, tok{IDENTIFIER, "π2"},
		tok{WHITE_SPACE, " "}, tok{EQ, "="}, tok{WHITE_SPACE, " "}, tok{IDENTIFIER, "ℕ"})
	expectFirst(t, "→", 0, tok{BAD_CHARACTER, "→"})
}

// A reused lexer allocates nothing once its buffers have grown.
func TestReuseAllocatesNothing(t *testing.T) {
	src := []byte("package a\n\nclass C(val x: Int) {\n    fun f() = \"v=${x + 1} $x\" /* c */\n}\n")
	var lx Lexer
	lx.Tokenize(src)
	if n := testing.AllocsPerRun(100, func() { lx.Tokenize(src) }); n != 0 {
		t.Fatalf("Lexer.Tokenize allocates %v times per run", n)
	}
}

// checkInvariants: tokens cover the text without gaps, in order.
func checkInvariants(t *testing.T, src []byte) {
	tk, err := Tokenize(src)
	if err != nil {
		t.Fatal(err)
	}
	if len(tk.Starts) != tk.Len()+1 || tk.Starts[tk.Len()] != uint32(len(src)) {
		t.Fatalf("%q: bad sentinel", src)
	}
	var rebuilt bytes.Buffer
	for i := range tk.Kinds {
		a, b := tk.Range(i)
		if a > b || (b == a && tk.Kinds[i] != DANGLING_NEWLINE) {
			t.Fatalf("%q: token %d %v has range %d..%d", src, i, tk.Kinds[i], a, b)
		}
		rebuilt.Write(src[a:b])
	}
	if !bytes.Equal(rebuilt.Bytes(), src) {
		t.Fatalf("%q: tokens do not rebuild the text", src)
	}
}

func FuzzTokenize(f *testing.F) {
	for _, s := range []string{"", "val x = 1..2", "\"a$b${c}\"", "$$\"$a$$b\"", "\"\"\"a\"\"\"\"", "`", "'\\", "\"${\"${", "0x1.e+", "#!x\n#", "\"$\n"} {
		f.Add([]byte(s))
	}
	f.Fuzz(func(t *testing.T, src []byte) { checkInvariants(t, src) })
}

// Long `$` runs outside strings lex in linear time (each `$` is a BAD_CHARACTER token).
func TestDollarRunsAreLinear(t *testing.T) {
	src := bytes.Repeat([]byte{'$'}, 4<<20)
	start := time.Now()
	tk, err := Tokenize(src)
	if err != nil {
		t.Fatal(err)
	}
	if tk.Len() != len(src) {
		t.Fatalf("%d tokens", tk.Len())
	}
	if d := time.Since(start); d > 2*time.Second {
		t.Fatalf("4 MiB of '$' took %v", d)
	}
	expectTokens(t, "$$x$\"a\"", tok{BAD_CHARACTER, "$"}, tok{FIELD_IDENTIFIER, "$x"}, tok{INTERPOLATION_PREFIX, "$"},
		tok{OPEN_QUOTE, "\""}, tok{REGULAR_STRING_PART, "a"}, tok{CLOSING_QUOTE, "\""})
}
