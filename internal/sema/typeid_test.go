package sema

import "testing"

// Interned types use tag 0 only: the tags above it stay free for directly encoded types.
func TestInternedTypesAreGlobal(t *testing.T) {
	ts := []TypeId{
		ClassType(ClassId(1), nil, false),
		TypeVariableType(AllocTypeVar(Name(0), 0, 0), true),
		TypeParameterType(TypeParamId(1), false),
	}
	for _, x := range ts {
		if !x.IsGlobal() || x.Tag() != TypeIdTagGlobal || uint32(x)&TypeIdIndexMask != uint32(x) {
			t.Errorf("type %d: tag %d, global %v", x, x.Tag(), x.IsGlobal())
		}
	}
	if TypeId(TypeIdLocalBit).Tag() < 0x8 || TypeId(TypeIdTagStub<<TypeIdTagShift).IsGlobal() {
		t.Error("tag layout: the local bit or a direct tag reads as global")
	}
}
