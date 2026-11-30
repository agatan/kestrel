package lint

import (
	"testing"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func signatureOf(t *testing.T, src string, kind Kind, nth int) string {
	t.Helper()
	tree, err := ParseFile([]byte(src))
	if err != nil {
		t.Fatal(err)
	}
	for id := NodeID(0); int(id) < tree.Len(); id++ {
		if tree.Kind(id) == kind {
			if nth == 0 {
				return fullSignature(tree, id, "A.kt")
			}
			nth--
		}
	}
	t.Fatalf("no node %v", kind)
	return ""
}

func TestSignatures(t *testing.T) {
	for _, c := range []struct {
		src  string
		kind Kind
		nth  int
		want string
	}{
		{"class A<T> : B(), C {\n  /** doc */\n  fun foo(a: Int,\n    b: Int): String = \"\"\n}\n", FUN, 0, "A$fun foo: String"},
		{"object O { fun bar(x: Int) {} }\n", FUN, 0, "O$fun bar"},
		{"class A<T, R : Any> : B(), C, D<T>\n", CLASS, 0, "A<T, R : Any> : BCD"},
		{"class Outer { class Inner }\n", CLASS, 1, "Outer$Inner"},
		{"object T {\n  val x =   foo(\n    1)\n}\n", PROPERTY, 0, "T$val x = foo( 1)"},
	} {
		if got := signatureOf(t, c.src, c.kind, c.nth); got != c.want {
			t.Errorf("%q: %q, want %q", c.src, got, c.want)
		}
	}
	tree, err := ParseFile([]byte("package a.b\n\nval x = 1\n"))
	if err != nil {
		t.Fatal(err)
	}
	if got := fullSignature(tree, RootNode, "A.kt"); got != "a.b.A.kt" {
		t.Errorf("file signature %q", got)
	}
}
