package sema

// The layout of a TypeId (32 bits). The four upper bits are a tag (see docs/GO_REWRITE.md,
// "Zero-base plan, P0" and "P5"):
//
//	tag 0x0       [0000][table index:28]                   interned (0: none), unless 0x3-0x7
//	tag 0x1       [0001][nullability:2][type variable:26]  a type variable type without attributes
//	tag 0x2       [0010][stub kind:2][nullability:2][type variable:24]  a stub type likewise
//	tag 0x3       [0011][table index:28]  a class type without arguments, not marked nullable
//	tag 0x4       [0100][table index:28]  the same, marked nullable
//	tag 0x5       [0101][table index:28]  a class type with arguments, not marked nullable
//	tag 0x6       [0110][table index:28]  the same, marked nullable
//	tag 0x7       [0111][table index:28]  a type parameter type, not marked nullable
//	tag 0x8-0xF   ids local to an inference region (bit 31); layout open: the P0 counters showed
//	              that one 15-bit region id per resolved body would cover only about 1.6 times
//	              the bodies of Exposed, so region ids must be reusable (with a generation check)
//
// Tags 0x3-0x7 are given to interned types (Wave 2 W1b) whose interning key has no other
// field set (no attributes, ErrNullable unknown, not for subtyping): their kind and
// nullability, and for the first and last whether they have arguments, are read from the id
// without the table. Every other interned type has tag 0. The tag follows from the key, so id
// equality stays type equality.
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
	TypeIdTagClass        = 0x3
	TypeIdTagClassN       = 0x4
	TypeIdTagGeneric      = 0x5
	TypeIdTagGenericN     = 0x6
	TypeIdTagParameter    = 0x7
	// TypeIdLocalBit marks an id local to an inference region.
	TypeIdLocalBit = 1 << 31
)

// The table's capacity is the index space of the 28 bits under the tag.
const _ = uint32(TypeIdIndexMask + 1 - maxChunks*chunkSize)
const _ = uint32(maxChunks*chunkSize - (TypeIdIndexMask + 1))

// Tag is the tag of the id.
func (t TypeId) Tag() uint32 { return uint32(t) >> TypeIdTagShift }

// IsDirect reports whether the type is encoded in the id (a type variable or stub type): it
// has no slot in the type table, and Data panics on it.
func (t TypeId) IsDirect() bool {
	tag := t.Tag()
	return tag == TypeIdTagTypeVariable || tag == TypeIdTagStub
}

// HasTableSlot reports whether the type is stored in the type table: tag 0 and the table
// tags 0x3-0x7 (not the directly encoded tags 1 and 2, nor the reserved 0x8-0xF). Its index is
// Index.
func (t TypeId) HasTableSlot() bool { return tableTagSet>>t.Tag()&1 != 0 }

const tableTagSet = 1<<TypeIdTagGlobal | 1<<TypeIdTagClass | 1<<TypeIdTagClassN | 1<<TypeIdTagGeneric | 1<<TypeIdTagGenericN | 1<<TypeIdTagParameter

// Index is the table index of a type with a table slot. Any other id keeps its tag bits, which
// index past the table (a use of it panics instead of reading another type).
func (t TypeId) Index() uint32 { return uint32(t) & indexMasks[uint32(t)>>TypeIdTagShift] }

// tableTag is the tag of an interned type: 0x3-0x7 for the rigid class and type parameter
// types described in the layout, 0 otherwise.
func (d *TypeData) tableTag() uint32 {
	if d.attrsID != 0 || d.ErrNullable != BoolUnknown || d.ForSubtyping {
		return TypeIdTagGlobal
	}
	switch d.Kind {
	case KClass:
		tag := uint32(TypeIdTagClass)
		if d.list.n != 0 {
			tag = TypeIdTagGeneric
		}
		if d.Nullable {
			tag++
		}
		return tag
	case KTypeParameter:
		if !d.Nullable {
			return TypeIdTagParameter
		}
	}
	return TypeIdTagGlobal
}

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

// Value is the stored form of t by value, for any type (Data only has those of the table):
// no allocation where the caller keeps it local.
func (t TypeId) Value() TypeData {
	if tag := t.Tag(); tag-1 < 2 {
		// A type variable (tag 1: nullability bit 26) or stub type (tag 2: bit 24, stub kind 26).
		shift := TypeIdTagShift - 2*tag
		return TypeData{Kind: KTypeVariable - TypeIdTagTypeVariable + TypeKind(tag), Var: TypeVarId(uint32(t) & (1<<shift - 1)), Nullable: uint32(t)>>shift&1 != 0,
			ForSubtyping: (uint32(t)>>stubKindShift)&(tag>>1) != 0}
	}
	return *t.Data() // tags 0 and 0x3-0x7; Data panics on the reserved tags
}
