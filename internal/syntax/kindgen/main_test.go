package main

import (
	"bytes"
	"os"
	"strings"
	"testing"
)

// kind_gen.go is what kindgen makes of the current kinds.def: a kind added there
// fails here until `go generate ./internal/syntax` runs.
func TestKindGenIsUpToDate(t *testing.T) {
	src, err := os.ReadFile("../kinds.def")
	if err != nil {
		t.Fatal(err)
	}
	want, err := generate(string(src))
	if err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile("../kind_gen.go")
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("internal/syntax/kind_gen.go is stale: run `go generate ./internal/syntax`")
	}
}

func TestRejectsUnknownLines(t *testing.T) {
	for _, src := range []string{
		"\nkinds! {\n    tokens {\n        A = \"a\",\n        B, // no debug name\n    }\n    nodes {\n    }\n}\n",
		"\nkinds! {\n    tokens {\n        A = \"a\",\n    }\n    nodes {\n        A = \"again\",\n    }\n}\n",
	} {
		if _, err := generate(src); err == nil {
			t.Errorf("accepted %q", src)
		}
	}
	ok := "\nkinds! {\n    tokens {\n        // comment\n        A = \"a\",\n\n    }\n    nodes {\n        N = \"n\",\n    }\n}\n"
	out, err := generate(ok)
	if err != nil || !strings.Contains(string(out), "LAST_TOKEN") {
		t.Fatalf("%v\n%s", err, out)
	}
}
