package library

import (
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
)

func set(v int32) proto.Opt[int32] { return proto.Opt[int32]{V: v, Set: true} }

// A type table whose ids form a cycle (malformed metadata) is a deserialization error, not an
// endless recursion.
func TestCyclicTypeTable(t *testing.T) {
	for _, c := range []struct {
		name string
		typ  proto.Type
	}{
		{"outer", proto.Type{ClassName: set(0), OuterTypeId: set(0)}},
		{"abbreviated", proto.Type{ClassName: set(0), AbbreviatedTypeId: set(0)}},
		{"argument", proto.Type{ClassName: set(0), Argument: []proto.TypeArgument{{TypeId: set(0)}}}},
	} {
		tt := &metadata.TypeTable{Types: []proto.Type{c.typ}}
		d := &typeDeserializer{names: newNames(metadata.NewJvmNameResolver(&proto.StringTableTypes{Record: []proto.StringTableRecord{{Range: set(1)}}}, []string{"a/A"})), table: tt, annotations: builtinsAnnotations}
		_, err := d.typ(&tt.Types[0])
		if err == nil || !strings.Contains(err.Error(), "cyclic") {
			t.Errorf("%s: got %v, want a cyclic type error", c.name, err)
		}
	}
}

// An InnerClasses attribute whose outer classes form a cycle resolves in bounded time.
func TestCyclicInnerClasses(t *testing.T) {
	info := innerClassesInfo{
		"p/A$B": {outer: "p/A$C", name: "B", hasOuter: true, hasName: true},
		"p/A$C": {outer: "p/A$B", name: "C", hasOuter: true, hasName: true},
	}
	if id := info.resolveNameByInternalName("p/A$B"); id == 0 {
		t.Fatal("no class id")
	}
}
