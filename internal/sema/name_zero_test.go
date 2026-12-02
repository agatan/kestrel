package sema

import "testing"

// The zero ids (none) render without recursing through their zero data.
func TestZeroIdsRender(t *testing.T) {
	if s := ClassId(0).String(); s != "<no class>" {
		t.Fatal(s)
	}
	if s := FqName(0).String() + FqName(0).SlashString(); s != "<no name><no name>" {
		t.Fatal(s)
	}
}
