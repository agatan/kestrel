package sema

import (
	"testing"
	"unsafe"
)

// A name interned from a string aliasing a reused buffer keeps its text (class file strings
// are zero-copy views of read buffers).
func TestNewNameCopiesAliasedKey(t *testing.T) {
	buf := []byte("aliasedNameXyz")
	n := NewName(unsafe.String(&buf[0], len(buf)))
	copy(buf, "overwrittenAbc")
	if got := n.String(); got != "aliasedNameXyz" {
		t.Fatalf("name text changed: %q", got)
	}
	if NewName("aliasedNameXyz") != n {
		t.Fatal("lookup by the original text fails")
	}
	if NewName("overwrittenAbc") == n {
		t.Fatal("lookup by the buffer's new text finds the name")
	}
}
