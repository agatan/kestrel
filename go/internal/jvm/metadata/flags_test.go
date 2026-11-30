package metadata

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/jvm/metadata/proto"
)

// The layout of Flags.java at 2.4.21.
func TestFlagLayout(t *testing.T) {
	for _, c := range []struct {
		name          string
		f             FlagField
		offset, width uint8
	}{
		{"VISIBILITY", VisibilityFlag, 1, 3}, {"MODALITY", ModalityFlag, 4, 2}, {"CLASS_KIND", ClassKindFlag, 6, 3},
		{"HAS_ENUM_ENTRIES", HasEnumEntries, 15, 1}, {"RETURN_VALUE_STATUS_CTOR", ReturnValueStatusCtor, 6, 2},
		{"MEMBER_KIND", MemberKindFlag, 6, 2}, {"IS_STATIC_FUNCTION", IsStaticFunction, 18, 1}, {"HAS_GETTER", HasGetter, 9, 1},
		{"IS_STATIC_PROPERTY", IsStaticProperty, 19, 1}, {"IS_INLINE_ACCESSOR", IsInlineAccessor, 8, 1}, {"IS_NOINLINE", IsNoinline, 3, 1},
	} {
		if c.f.Offset != c.offset || c.f.Width != c.width {
			t.Errorf("%s: %+v, want offset %d width %d", c.name, c.f, c.offset, c.width)
		}
	}
	if v, ok := VisibilityOf(6); !ok || v != proto.VisibilityPublic {
		t.Error("default class flags: public")
	}
	if k, ok := ClassKindOf(6); !ok || k != proto.ClassKindClass {
		t.Error("default class flags: class")
	}
	if !HasGetter.Get(518) || IsVar.Get(518) {
		t.Error("default property flags")
	}
	if _, ok := VisibilityOf(0b1110); ok {
		t.Error("visibility 7 names no entry")
	}
	if got := LoadOldFlags(0b1_0000_0001_1111); got != 0b100_0001_1111 {
		t.Errorf("old flags: %b", got)
	}
}
