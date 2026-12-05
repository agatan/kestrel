package sema

import (
	"fmt"

	"github.com/agatan/ktrs/internal/perfcount"
)

// The layout of a TypeId (32 bits). The four upper bits are a tag (see docs/GO_REWRITE.md,
// "Zero-base plan, P0" and "P5"):
//
//	tag 0x0       [0000][global index:28]                  interned (0: none)
//	tag 0x1       [0001][nullability:2][type variable:26]  a type variable type without attributes
//	tag 0x2       [0010][stub kind:2][nullability:2][type variable:24]  a stub type likewise
//	tag 0x3-0x7   reserved
//	tag 0x8-0xF   ids local to an inference region (bit 31); layout open: the P0 counters showed
//	              that one 15-bit region id per resolved body would cover only about 1.6 times
//	              the bodies of Exposed, so region ids must be reusable (with a generation check)
//
// Nullability is 0 (not null) or 1 (nullable); stub kind is 0 or 1 (for subtyping). The types
// of inference variables are made and compared all over inference: encoded, they take no slot
// of the global table (which never shrinks) and no lookup. A directly encoded type is
// canonical: Intern encodes every type that can be encoded (a type variable or stub type
// without attributes whose variable fits) and never interns one, so id equality stays type
// equality. Variables past the encodable range, and types with attributes, are interned.
const (
	TypeIdTagShift  = 28
	TypeIdIndexMask = 1<<TypeIdTagShift - 1

	TypeIdTagGlobal       = 0x0
	TypeIdTagTypeVariable = 0x1
	TypeIdTagStub         = 0x2
	// TypeIdLocalBit marks an id local to an inference region.
	TypeIdLocalBit = 1 << 31
)

// The global table never hands out an id with a tag: its capacity is the index space of tag 0.
const _ = uint32(TypeIdIndexMask + 1 - maxChunks*chunkSize)
const _ = uint32(maxChunks*chunkSize - (TypeIdIndexMask + 1))

// Tag is the tag of the id.
func (t TypeId) Tag() uint32 { return uint32(t) >> TypeIdTagShift }

// IsGlobal reports whether the id is an index of the global type table.
func (t TypeId) IsGlobal() bool { return uint32(t)>>TypeIdTagShift == TypeIdTagGlobal }

const (
	typeVarNullableShift = 26
	typeVarVarMask       = 1<<typeVarNullableShift - 1
	stubNullableShift    = 24
	stubKindShift        = 26
	stubVarMask          = 1<<stubNullableShift - 1
)

// encodable reports whether d is a type the id encodes (attrs: its attribute id).
func (d *TypeSpec) encodable(attrs uint32) bool {
	// Everything of the interning key must be in the id: other fields set (ErrNullable, the
	// ForSubtyping of a type variable) keep the type in the table.
	if attrs != 0 || d.Var == 0 || d.ErrNullable != BoolUnknown {
		return false
	}
	switch d.Kind {
	case KTypeVariable:
		return !d.ForSubtyping && d.Var <= typeVarVarMask
	case KStub:
		return d.Var <= stubVarMask
	}
	return false
}

func encodeTypeVariable(v TypeVarId, nullable bool) TypeId {
	id := uint32(TypeIdTagTypeVariable)<<TypeIdTagShift | uint32(v)
	if nullable {
		id |= 1 << typeVarNullableShift
	}
	return TypeId(id)
}

func encodeStub(v TypeVarId, nullable, forSubtyping bool) TypeId {
	id := uint32(TypeIdTagStub)<<TypeIdTagShift | uint32(v)
	if nullable {
		id |= 1 << stubNullableShift
	}
	if forSubtyping {
		id |= 1 << stubKindShift
	}
	return TypeId(id)
}

// encode is the encoded id of d (encodable).
func (d *TypeSpec) encode() TypeId {
	if d.Kind == KTypeVariable {
		return encodeTypeVariable(d.Var, d.Nullable)
	}
	return encodeStub(d.Var, d.Nullable, d.ForSubtyping)
}

// TypeVar is the variable of a type variable or stub type (0 for other types).
func (t TypeId) TypeVar() TypeVarId {
	switch t.Tag() {
	case TypeIdTagTypeVariable:
		return TypeVarId(uint32(t) & typeVarVarMask)
	case TypeIdTagStub:
		return TypeVarId(uint32(t) & stubVarMask)
	case TypeIdTagGlobal:
		if d := t.Data(); d.Kind == KTypeVariable || d.Kind == KStub {
			return d.Var
		}
	}
	return 0
}

// Stub is the variable and kind of a stub type (ok false for other types).
func (t TypeId) Stub() (v TypeVarId, forSubtyping bool, ok bool) {
	switch t.Tag() {
	case TypeIdTagStub:
		return TypeVarId(uint32(t) & stubVarMask), uint32(t)>>stubKindShift&1 != 0, true
	case TypeIdTagGlobal:
		if d := t.Data(); d.Kind == KStub {
			return d.Var, d.ForSubtyping, true
		}
	}
	return 0, false, false
}

// Nullability is the marked nullability of t (IsMarkedNullable).
func (t TypeId) Nullability() bool { return t.IsMarkedNullable() }

var directDataCopies = perfcount.NewCounter("type: Data() copies of directly encoded types")

// Value is the stored form of t by value: no allocation for an encoded type, where the
// caller keeps it local (Data copies it to the heap).
func (t TypeId) Value() TypeData {
	switch t.Tag() {
	case TypeIdTagTypeVariable:
		return TypeData{Kind: KTypeVariable, Var: TypeVarId(uint32(t) & typeVarVarMask), Nullable: uint32(t)>>typeVarNullableShift&1 != 0}
	case TypeIdTagStub:
		return TypeData{Kind: KStub, Var: TypeVarId(uint32(t) & stubVarMask), Nullable: uint32(t)>>stubNullableShift&1 != 0,
			ForSubtyping: uint32(t)>>stubKindShift&1 != 0}
	}
	return *t.Data()
}

// directData is the stored form of an encoded type: a fresh copy (never in the table).
func (t TypeId) directData() *TypeData {
	if perfcount.On {
		directDataCopies.Add(1)
	}
	if t.Tag() != TypeIdTagTypeVariable && t.Tag() != TypeIdTagStub {
		panic(fmt.Sprintf("sema: type id %#x has no stored form", uint32(t)))
	}
	d := t.Value()
	return &d
}
