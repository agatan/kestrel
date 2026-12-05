package sema

// Kotlin types: the counterpart of FIR's ConeKotlinType hierarchy (port of
// crates/ktrs_sema/src/types.rs; compiler/fir/cones in the Kotlin project, Apache-2.0).
//
// Types are immutable and hash-consed into a global table: a TypeId is a uint32 and type
// equality (attributes included) is id equality. Classifiers are referenced by ClassId, like
// FIR lookup tags, so types never force symbol loading.

import (
	"encoding/binary"
	"sync"
	"sync/atomic"
)

// TypeParamId is a declared type parameter (see symbols.go); 0 is none.
type TypeParamId uint32

// TypeVarId is an inference type variable (unique per constraint system creation).
type TypeVarId uint32

type Variance uint8

const (
	Invariant Variance = iota
	In
	Out
)

func (v Variance) String() string { return [...]string{"Invariant", "In", "Out"}[v] }

// ProjectionKind is the ConeTypeProjection variant.
type ProjectionKind uint8

const (
	ProjStar ProjectionKind = iota
	ProjInvariant
	ProjIn
	ProjOut
	// ProjConflicting is ConeKotlinTypeConflictingProjection.
	ProjConflicting
)

// Projection is ConeTypeProjection: Type is 0 for a star projection.
type Projection struct {
	Kind ProjectionKind
	Type TypeId
}

var StarProjection = Projection{}

func InvariantOf(t TypeId) Projection   { return Projection{ProjInvariant, t} }
func InOf(t TypeId) Projection          { return Projection{ProjIn, t} }
func OutOf(t TypeId) Projection         { return Projection{ProjOut, t} }
func ConflictingOf(t TypeId) Projection { return Projection{ProjConflicting, t} }

func (p Projection) IsStar() bool { return p.Kind == ProjStar }

// TypeOrNone is the projected type; false for a star projection.
func (p Projection) TypeOrNone() (TypeId, bool) { return p.Type, p.Kind != ProjStar }

// Variance is the projection kind; false for a star projection.
func (p Projection) Variance() (Variance, bool) {
	switch p.Kind {
	case ProjInvariant, ProjConflicting:
		return Invariant, true
	case ProjIn:
		return In, true
	case ProjOut:
		return Out, true
	}
	return 0, false
}

// ErrorKindTag is the cause of an error type (the ConeDiagnostic subset relevant to types).
type ErrorKindTag uint8

const (
	ErrUnresolvedType ErrorKindTag = iota
	ErrUnresolvedQualifier
	// ErrUninferred is ConeCannotInferTypeParameterType with isUninferredParameter (Param may
	// be 0).
	ErrUninferred
	// ErrCannotInferTypeParameterType: the non-projection parametrization of a SAM type whose
	// star-projected type parameter has a cycle in its upper bounds; Text is the reason.
	ErrCannotInferTypeParameterType
	ErrRecursionInImplicitTypes
	// ErrCannotInferValueParameterType: a lambda parameter type (Name; 0 for `it`) neither
	// declared nor known; TopLevelLambda as isTopLevelLambda.
	ErrCannotInferValueParameterType
	// ErrCannotBeResolved: an access whose diagnostic ends the resolution of its users.
	ErrCannotBeResolved
	ErrOther
	// ErrSyntax is ConeSyntaxDiagnostic (Text: the reason) of a raw builder error type ref.
	ErrSyntax
	// ErrInferenceError is ConeSimpleDiagnostic(Text, DiagnosticKind.InferenceError).
	ErrInferenceError
)

type ErrorKind struct {
	Tag            ErrorKindTag
	Text           string
	Param          TypeParamId
	Name           Name
	TopLevelLambda bool
}

// TypeArgumentSource is FirTypeRefSource: the type ref of a written type argument (0 for a
// star projection or a fallback) and where to report.
type TypeArgumentSource struct {
	TypeRef  TypeRefId
	Source   Source
	Implicit bool
}

// Attribute flags (ConeAttributes).
const (
	AttrExtensionFunctionType uint16 = 1 << iota
	AttrUnsafeVariance
	AttrExact
	AttrNoInfer
	AttrEnhancedNullability
	AttrRaw
	AttrParameterName
	AttrImplicitFlexible
	// AttrExplicitTypeArgumentFeature: the ExplicitTypeArgument attribute's relevantFeature is
	// DontMakeExplicitNullableJavaTypeArgumentsFlexible.
	AttrExplicitTypeArgumentFeature
)

// Attrs are the special attributes of a type (ConeAttributes).
type Attrs struct {
	Flags uint16
	// Abbreviation is the type alias form, for rendering and some checkers.
	Abbreviation TypeId
	// ContextFunctionTypeParams is the number of context parameters of a context function
	// type.
	ContextFunctionTypeParams uint8
	// Annotations are the type-use annotations by class id.
	Annotations []ClassId
	// ParameterName is @ParameterName("x") on function type parameters.
	ParameterName Name
	// RefinedTypeForDataFlow is RefinedTypeForDataFlowTypeAttribute.
	RefinedTypeForDataFlow TypeId
	// Source is SourceAttribute (set by the upper bound checkers only).
	Source *TypeArgumentSource
	// ExplicitTypeArgument is ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute: the
	// written type argument a flexible type was made from (its relevantFeature is the
	// AttrExplicitTypeArgumentFeature flag).
	ExplicitTypeArgument TypeId
	// BoundClass is ConeClassLikeLookupTagImpl.boundSymbol of a class type the type resolver
	// resolved to a class that is not its ClassId's class in the provider (a redeclared class):
	// kotlinc's symbols own their lookup tags, so such a type keeps its class. Not part of
	// type equality (lookup tags are equal by ClassId).
	BoundClass ClassSymbol
}

var noAttrs Attrs

func (a *Attrs) IsEmpty() bool {
	return a.Flags == 0 && a.Abbreviation == 0 && a.ContextFunctionTypeParams == 0 && len(a.Annotations) == 0 &&
		a.ParameterName == 0 && a.RefinedTypeForDataFlow == 0 && a.Source == nil && a.ExplicitTypeArgument == 0 && a.BoundClass == 0
}

// Equal compares attribute sets.
func (a *Attrs) Equal(b *Attrs) bool {
	if a.Flags != b.Flags || a.Abbreviation != b.Abbreviation || a.ContextFunctionTypeParams != b.ContextFunctionTypeParams ||
		a.ParameterName != b.ParameterName || a.RefinedTypeForDataFlow != b.RefinedTypeForDataFlow || len(a.Annotations) != len(b.Annotations) ||
		a.ExplicitTypeArgument != b.ExplicitTypeArgument || a.BoundClass != b.BoundClass {
		return false
	}
	for i := range a.Annotations {
		if a.Annotations[i] != b.Annotations[i] {
			return false
		}
	}
	if (a.Source == nil) != (b.Source == nil) {
		return false
	}
	return a.Source == nil || *a.Source == *b.Source
}

// IntegerLiteral is ConeIntegerLiteralConstantType / ConeIntegerConstantOperatorType data.
type IntegerLiteral struct {
	// Value of a constant type (0 for operator types).
	Value      int64
	IsUnsigned bool
	// IsOperatorResult: ConeIntegerConstantOperatorType.
	IsOperatorResult bool
	// Possible is the bitmask of possible types: Int=1, Long=2, Byte=4, Short=8, UInt=16,
	// ULong=32, UByte=64, UShort=128; low to high is upstream's possibleTypes order.
	Possible uint8
}

// CaptureStatus is org.jetbrains.kotlin.types.model.CaptureStatus.
type CaptureStatus uint8

const (
	CaptureForSubtyping CaptureStatus = iota
	CaptureForIncorporation
	CaptureFromExpression
)

// CapturedConstructorId is a ConeCapturedTypeConstructor: every capture creates a fresh one,
// and captured types are equal iff their constructors (and nullability) are.
type CapturedConstructorId uint32

type CapturedConstructorData struct {
	Projection    Projection
	LowerType     TypeId
	CaptureStatus CaptureStatus
	// supertypes is a `var` upstream, assigned once right after creation (they may refer to
	// the captured type itself); unset means null.
	supertypes    atomic.Pointer[[]TypeId]
	TypeParameter TypeParamId
}

var capturedConstructors = NewArena[CapturedConstructorData]()

func AllocCapturedConstructor(projection Projection, lower TypeId, status CaptureStatus, param TypeParamId) CapturedConstructorId {
	return CapturedConstructorId(capturedConstructors.Alloc(func(d *CapturedConstructorData) {
		d.Projection, d.LowerType, d.CaptureStatus, d.TypeParameter = projection, lower, status, param
	}))
}

func (c CapturedConstructorId) Data() *CapturedConstructorData {
	return capturedConstructors.Get(uint32(c))
}

// Supertypes are empty when never initialized (supertypes.orEmpty()). The slice is shared:
// callers must not write to it (appending reallocates, its capacity is clipped).
func (c CapturedConstructorId) Supertypes() []TypeId {
	if p := c.Data().supertypes.Load(); p != nil {
		return (*p)[:len(*p):len(*p)]
	}
	return nil
}

// HasSupertypes reports whether the supertypes were assigned (else they are null).
func (c CapturedConstructorId) HasSupertypes() bool { return c.Data().supertypes.Load() != nil }

// InitSupertypes assigns the supertypes; upstream does it exactly once. It keeps a copy, so
// the caller may reuse ts.
func (c CapturedConstructorId) InitSupertypes(ts []TypeId) {
	ts = append([]TypeId(nil), ts...)
	if !c.Data().supertypes.CompareAndSwap(nil, &ts) {
		panic("sema: supertypes of a captured type constructor initialized twice")
	}
}

// TypeVarKind is the ConeTypeVariable subclass.
type TypeVarKind uint8

const (
	TypeVarPlain TypeVarKind = iota
	TypeVarTypeParameterBased
	TypeVarPostponedAtom
	TypeVarLambdaParameterType
	TypeVarLambdaReturnType
)

type TypeVarData struct {
	DebugName             Name
	OriginalTypeParameter TypeParamId
	// ContainedInInvariantOrContravariantPositions is mutable upstream.
	ContainedInInvariantOrContravariantPositions atomic.Bool
	Kind                                         TypeVarKind
}

var typeVars = NewArena[TypeVarData]()

func AllocTypeVar(name Name, original TypeParamId, kind TypeVarKind) TypeVarId {
	return TypeVarId(typeVars.Alloc(func(d *TypeVarData) { d.DebugName, d.OriginalTypeParameter, d.Kind = name, original, kind }))
}

func (v TypeVarId) Data() *TypeVarData { return typeVars.Get(uint32(v)) }

// TypeKind is the ConeKotlinType variant.
type TypeKind uint8

const (
	// KClass is ConeClassLikeTypeImpl.
	KClass TypeKind = iota
	// KTypeParameter is ConeTypeParameterType.
	KTypeParameter
	// KFlexible is ConeFlexibleType (ConeRawType when the attributes have AttrRaw).
	KFlexible
	// KDefinitelyNotNull is ConeDefinitelyNotNullType.
	KDefinitelyNotNull
	// KIntersection is ConeIntersectionType.
	KIntersection
	// KCaptured is ConeCapturedType.
	KCaptured
	// KTypeVariable is ConeTypeVariableType.
	KTypeVariable
	// KStub is ConeStubType (builder inference).
	KStub
	// KIntegerLiteral is ConeIntegerLiteralType.
	KIntegerLiteral
	// KError is ConeErrorType: ErrorID makes every error distinct (FIR uses identity).
	KError
	// KDynamic is ConeDynamicType.
	KDynamic
)

// Nullability of an error type: Boolean? upstream.
type OptBool uint8

const (
	BoolUnknown OptBool = iota
	BoolFalse
	BoolTrue
)

// TypeSpec describes a type to intern (the input of Intern; TypeData is the stored form).
// The fields used depend on Kind:
//   - KClass: Class, Args, Nullable
//   - KTypeParameter: Param, Nullable
//   - KFlexible, KDynamic: Lower, Upper
//   - KDefinitelyNotNull: the original in Lower
//   - KIntersection: Types, UpperBoundForApproximation in Upper
//   - KCaptured: Constructor, Nullable
//   - KTypeVariable: Var, Nullable; KStub: Var, Nullable, ForSubtyping
//   - KIntegerLiteral: Lit, Nullable
//   - KError: ErrorID (from NewErrorID), the delegated type in Lower, ErrNullable
type TypeSpec struct {
	Kind         TypeKind
	Nullable     bool
	ForSubtyping bool
	ErrNullable  OptBool
	Class        ClassId
	Param        TypeParamId
	Var          TypeVarId
	Constructor  CapturedConstructorId
	Lower, Upper TypeId
	ErrorID      uint32
	Args         []Projection
	Types        []TypeId
	Lit          IntegerLiteral
	// Attrs nil or empty: none.
	Attrs *Attrs
}

// TypeData is a stored type. It holds no pointers, so the garbage collector never scans the
// (large) type table: arguments and intersection components live in noscan slabs,
// attributes and error causes in side tables, all referenced by uint32.
type TypeData struct {
	Kind         TypeKind
	Nullable     bool
	ForSubtyping bool
	ErrNullable  OptBool
	Class        ClassId
	Param        TypeParamId
	Var          TypeVarId
	Constructor  CapturedConstructorId
	Lower, Upper TypeId
	ErrorID      uint32
	Lit          IntegerLiteral
	// list is the slab range of Args (KClass) or Types (KIntersection).
	list    slabRef
	attrsID uint32
	// flags are the TypeFlags of the type and everything in it (computed when interned).
	flags uint8
}

// TypeFlags tell what a type contains anywhere in it (arguments, bounds, components, the types
// of its attributes), so that a walk looking for one of them can skip a type without it. A
// captured type has them all (its constructor's types are not known when it is interned).
const (
	TypeFlagTypeParameter uint8 = 1 << iota
	TypeFlagTypeVariable        // a type variable or stub type
	TypeFlagCaptured
	TypeFlagFlexible // a flexible or dynamic type
	TypeFlagError
	typeFlagsAll = 1<<5 - 1
)

// Flags are the TypeFlags of t (all of them for an id of no table: an inference-local id).
func (t TypeId) Flags() uint8 {
	switch t.Tag() {
	case TypeIdTagTypeVariable, TypeIdTagStub:
		return TypeFlagTypeVariable
	case TypeIdTagClass, TypeIdTagClassN:
		return 0
	case TypeIdTagParameter:
		return TypeFlagTypeParameter
	case TypeIdTagGlobal, TypeIdTagGeneric, TypeIdTagGenericN:
		return t.Data().flags
	}
	return typeFlagsAll
}

// flagsOf are the TypeFlags of the type d describes, with attributes a.
func (d *TypeSpec) flagsOf(a *Attrs) uint8 {
	var f uint8
	switch d.Kind {
	case KTypeParameter:
		f = TypeFlagTypeParameter
	case KTypeVariable, KStub:
		f = TypeFlagTypeVariable
	case KCaptured:
		return typeFlagsAll
	case KFlexible, KDynamic:
		f = TypeFlagFlexible
	case KError:
		f = TypeFlagError
	}
	for _, p := range d.Args {
		if p.Kind != ProjStar {
			f |= p.Type.Flags()
		}
	}
	for _, x := range d.Types {
		f |= x.Flags()
	}
	for _, x := range [...]TypeId{d.Lower, d.Upper} {
		if x != 0 {
			f |= x.Flags()
		}
	}
	if a != nil {
		for _, x := range [...]TypeId{a.Abbreviation, a.RefinedTypeForDataFlow, a.ExplicitTypeArgument} {
			if x != 0 {
				f |= x.Flags()
			}
		}
	}
	return f
}

func (d *TypeData) Original() TypeId                   { return d.Lower }
func (d *TypeData) UpperBoundForApproximation() TypeId { return d.Upper }
func (d *TypeData) Delegated() TypeId                  { return d.Lower }

// Args are the arguments of a class type (shared; never modify).
func (d *TypeData) Args() []Projection {
	if d.Kind != KClass || d.list.n == 0 {
		return nil
	}
	return projSlab.slice(d.list)
}

// Types are the components of an intersection type (shared; never modify).
func (d *TypeData) Types() []TypeId {
	if d.Kind != KIntersection || d.list.n == 0 {
		return nil
	}
	return typeSlab.slice(d.list)
}

// Error is the cause of an error type.
func (d *TypeData) Error() *ErrorKind { return errorKinds.Get(d.ErrorID) }

// Attrs are the type's attributes (shared; never modify).
func (d *TypeData) Attrs() *Attrs {
	if d.attrsID == 0 {
		return &noAttrs
	}
	// attrsTable.Get without the generic call (it inlines this way).
	return &attrsTable.vals.chunks[d.attrsID>>chunkBits].Load()[d.attrsID&(chunkSize-1)]
}

// Spec is the description of the stored type (to derive another type from it).
func (d *TypeData) Spec() TypeSpec {
	s := TypeSpec{Kind: d.Kind, Nullable: d.Nullable, ForSubtyping: d.ForSubtyping, ErrNullable: d.ErrNullable, Class: d.Class,
		Param: d.Param, Var: d.Var, Constructor: d.Constructor, Lower: d.Lower, Upper: d.Upper, ErrorID: d.ErrorID, Lit: d.Lit,
		Args: d.Args(), Types: d.Types()}
	if d.attrsID != 0 {
		s.Attrs = attrsTable.Get(d.attrsID)
	}
	return s
}

// slab is an append-only, chunked store of pointer-free values handed out in ranges.
type slab[T any] struct {
	mu     sync.Mutex
	chunks [maxChunks]atomic.Pointer[[]T]
	cur    uint32 // chunk being filled
	used   uint32 // of chunk cur
}

type slabRef struct{ chunk, off, n uint32 }

const slabChunk = 1 << 16

func (s *slab[T]) add(xs []T) slabRef {
	if len(xs) == 0 {
		return slabRef{}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	c := s.chunks[s.cur].Load()
	if c == nil || int(s.used)+len(xs) > len(*c) {
		if c != nil {
			s.cur++
		}
		if s.cur >= maxChunks {
			panic("sema: slab overflow")
		}
		n := max(slabChunk, len(xs))
		chunk := make([]T, n)
		s.chunks[s.cur].Store(&chunk)
		c, s.used = &chunk, 0
	}
	r := slabRef{s.cur, s.used, uint32(len(xs))}
	copy((*c)[s.used:], xs)
	s.used += uint32(len(xs))
	return r
}

func (s *slab[T]) slice(r slabRef) []T {
	c := *s.chunks[r.chunk].Load()
	return c[r.off : r.off+r.n : r.off+r.n]
}

// TypeId is an interned type; 0 is none.
type TypeId uint32

var (
	// Sized for large projects: a project of 15k files interns about 5M types.
	typeTable  = NewBytesInterner[TypeData]()
	projSlab   slab[Projection]
	typeSlab   slab[TypeId]
	attrsTable = NewBytesInterner[Attrs]()
	errorKinds = NewArena[ErrorKind]()
)

// NewErrorID stores the cause of a new error type and returns its (unique) id.
func NewErrorID(kind ErrorKind) uint32 { return errorKinds.Alloc(func(k *ErrorKind) { *k = kind }) }

func (a *Attrs) key(b []byte) []byte {
	u32 := func(v uint32) { b = binary.LittleEndian.AppendUint32(b, v) }
	b = append(b, byte(a.Flags), byte(a.Flags>>8), a.ContextFunctionTypeParams)
	u32(uint32(a.Abbreviation))
	u32(uint32(a.ParameterName))
	u32(uint32(a.RefinedTypeForDataFlow))
	u32(uint32(a.ExplicitTypeArgument))
	u32(uint32(a.BoundClass))
	u32(uint32(len(a.Annotations)))
	for _, c := range a.Annotations {
		u32(uint32(c))
	}
	if s := a.Source; s != nil {
		b = append(b, 1)
		u32(uint32(s.TypeRef))
		u32(uint32(s.Source.Src))
		b = append(b, byte(s.Source.Kind), byte(s.Source.D), byte(s.Source.D>>8))
		if s.Implicit {
			b = append(b, 1)
		} else {
			b = append(b, 0)
		}
	} else {
		b = append(b, 0)
	}
	return b
}

// internAttrs is the id of an attribute set (0 for none).
func internAttrs(a *Attrs) uint32 {
	if a == nil || a.IsEmpty() {
		return 0
	}
	var buf [64]byte
	return attrsTable.Intern(a.key(buf[:0]), func() Attrs {
		c := *a
		if len(a.Annotations) > 0 {
			c.Annotations = append([]ClassId(nil), a.Annotations...)
		}
		if a.Source != nil {
			src := *a.Source
			c.Source = &src
		}
		return c
	})
}

// key is the identity encoding of the type (its interning key); attrs is its attribute id.
func (d *TypeSpec) key(b []byte, attrs uint32) []byte {
	u32 := func(v uint32) { b = binary.LittleEndian.AppendUint32(b, v) }
	flags := byte(0)
	if d.Nullable {
		flags |= 1
	}
	if d.ForSubtyping {
		flags |= 2
	}
	b = append(b, byte(d.Kind), flags, byte(d.ErrNullable))
	u32(attrs)
	switch d.Kind {
	case KClass:
		u32(uint32(d.Class))
		u32(uint32(len(d.Args)))
		for _, p := range d.Args {
			b = append(b, byte(p.Kind))
			u32(uint32(p.Type))
		}
	case KTypeParameter:
		u32(uint32(d.Param))
	case KFlexible, KDynamic:
		u32(uint32(d.Lower))
		u32(uint32(d.Upper))
	case KDefinitelyNotNull:
		u32(uint32(d.Lower))
	case KIntersection:
		u32(uint32(d.Upper))
		u32(uint32(len(d.Types)))
		for _, t := range d.Types {
			u32(uint32(t))
		}
	case KCaptured:
		u32(uint32(d.Constructor))
	case KTypeVariable, KStub:
		u32(uint32(d.Var))
	case KIntegerLiteral:
		b = binary.LittleEndian.AppendUint64(b, uint64(d.Lit.Value))
		lf := byte(0)
		if d.Lit.IsUnsigned {
			lf |= 1
		}
		if d.Lit.IsOperatorResult {
			lf |= 2
		}
		b = append(b, lf, d.Lit.Possible)
	case KError:
		// The id is unique per error: its cause needs no encoding.
		u32(d.ErrorID)
		u32(uint32(d.Lower))
	}
	return b
}

// Intern is the type described by d (d's slices are copied on a miss).
func Intern(d TypeSpec) TypeId {
	attrs := internAttrs(d.Attrs)
	if d.encodable(attrs) {
		return d.encode()
	}
	var buf [128]byte
	key := d.key(buf[:0], attrs)
	i := typeTable.Intern(key, func() TypeData {
		if d.encodable(attrs) {
			// Canonical encoding: an encodable type in the table would be a second id of it.
			panic("sema: interning a directly encoded type")
		}
		stored := TypeData{Kind: d.Kind, Nullable: d.Nullable, ForSubtyping: d.ForSubtyping, ErrNullable: d.ErrNullable, Class: d.Class,
			Param: d.Param, Var: d.Var, Constructor: d.Constructor, Lower: d.Lower, Upper: d.Upper, ErrorID: d.ErrorID, Lit: d.Lit,
			attrsID: attrs, flags: d.flagsOf(d.Attrs)}
		switch d.Kind {
		case KClass:
			stored.list = projSlab.add(d.Args)
		case KIntersection:
			stored.list = typeSlab.add(d.Types)
		}
		return stored
	})
	return TypeId(i | typeTable.Get(i).tableTag()<<TypeIdTagShift)
}

// Data is the stored form of a type of the table. A directly encoded type (a type variable or
// stub type) has none: its id indexes past the table's chunk directory, and Data panics on the
// bounds check instead of reading another type. Code that may see one reads it through Value
// or the accessors (Kind, TypeVar, Stub, Nullability, Attrs). Data calls nothing, so it inlines
// (inline cost 20, checked by TestHotAccessorsInline): it is read all over the type system.
func (t TypeId) Data() *TypeData {
	// The index under the tag; tags 1 and 2 keep their bits, which index past the directory.
	// The chunk of a published id is set before the id is handed out (a nil chunk would panic
	// too, never read another type).
	i := uint32(t) & indexMasks[uint32(t)>>TypeIdTagShift]
	return &typeTable.vals.chunks[i>>chunkBits].Load()[i&(chunkSize-1)]
}

// indexMasks take the table index out of an id by its tag (the directly encoded types keep
// everything, see Data).
var indexMasks = [16]uint32{TypeIdIndexMask, ^uint32(0), ^uint32(0), TypeIdIndexMask, TypeIdIndexMask, TypeIdIndexMask, TypeIdIndexMask,
	TypeIdIndexMask, ^uint32(0), ^uint32(0), ^uint32(0), ^uint32(0), ^uint32(0), ^uint32(0), ^uint32(0), ^uint32(0)}

// data0 is Data of a type with tag 0.
func (t TypeId) data0() *TypeData {
	return &typeTable.vals.chunks[uint32(t)>>chunkBits].Load()[uint32(t)&(chunkSize-1)]
}

func (t TypeId) Kind() TypeKind {
	if tag := t.Tag(); tag != TypeIdTagGlobal {
		return tagKinds[tag&7]
	}
	return t.data0().Kind
}

// tagKinds are the kinds of the tagged types (typeid.go).
var tagKinds = [8]TypeKind{TypeIdTagTypeVariable: KTypeVariable, TypeIdTagStub: KStub, TypeIdTagClass: KClass, TypeIdTagClassN: KClass,
	TypeIdTagGeneric: KClass, TypeIdTagGenericN: KClass, TypeIdTagParameter: KTypeParameter}

func (t TypeId) Attrs() *Attrs {
	if t.Tag() != TypeIdTagGlobal {
		return &noAttrs // tagged types have no attributes
	}
	return t.data0().Attrs()
}

func ClassType(class ClassId, args []Projection, nullable bool) TypeId {
	return Intern(TypeSpec{Kind: KClass, Class: class, Args: args, Nullable: nullable})
}

func ClassTypeWithAttrs(class ClassId, args []Projection, nullable bool, a *Attrs) TypeId {
	return Intern(TypeSpec{Kind: KClass, Class: class, Args: args, Nullable: nullable, Attrs: a})
}

func TypeParameterType(p TypeParamId, nullable bool) TypeId {
	return Intern(TypeSpec{Kind: KTypeParameter, Param: p, Nullable: nullable})
}

func FlexibleType(lower, upper TypeId) TypeId {
	return Intern(TypeSpec{Kind: KFlexible, Lower: lower, Upper: upper})
}

func DynamicType(lower, upper TypeId) TypeId {
	return Intern(TypeSpec{Kind: KDynamic, Lower: lower, Upper: upper})
}

func DefinitelyNotNullType(original TypeId) TypeId {
	return Intern(TypeSpec{Kind: KDefinitelyNotNull, Lower: original})
}

func IntersectionType(types []TypeId, upperBoundForApproximation TypeId) TypeId {
	return Intern(TypeSpec{Kind: KIntersection, Types: types, Upper: upperBoundForApproximation})
}

func TypeVariableType(v TypeVarId, nullable bool) TypeId {
	if v != 0 && v <= typeVarVarMask {
		return encodeTypeVariable(v, nullable)
	}
	return Intern(TypeSpec{Kind: KTypeVariable, Var: v, Nullable: nullable})
}

func StubType(v TypeVarId, nullable, forSubtyping bool) TypeId {
	if v != 0 && v <= stubVarMask {
		return encodeStub(v, nullable, forSubtyping)
	}
	return Intern(TypeSpec{Kind: KStub, Var: v, Nullable: nullable, ForSubtyping: forSubtyping})
}

func IntegerLiteralType(lit IntegerLiteral, nullable bool) TypeId {
	return Intern(TypeSpec{Kind: KIntegerLiteral, Lit: lit, Nullable: nullable})
}

func CapturedType(c CapturedConstructorId, nullable bool) TypeId {
	return Intern(TypeSpec{Kind: KCaptured, Constructor: c, Nullable: nullable})
}

// ErrorType is a fresh error type.
func ErrorType(kind ErrorKind) TypeId { return ErrorTypeWith(kind, 0, BoolUnknown) }

func ErrorTypeWith(kind ErrorKind, delegated TypeId, nullable OptBool) TypeId {
	return Intern(TypeSpec{Kind: KError, ErrorID: NewErrorID(kind), Lower: delegated, ErrNullable: nullable})
}

// NewCapturedTypeWithSupertypes is a captured type whose constructor's supertypes are set at
// creation.
func NewCapturedTypeWithSupertypes(projection Projection, supertypes []TypeId, lower TypeId, status CaptureStatus) TypeId {
	c := AllocCapturedConstructor(projection, lower, status, 0)
	c.InitSupertypes(supertypes)
	return CapturedType(c, false)
}

// NewCapturedType is ConeCapturedType(constructor = ConeCapturedTypeConstructor(...)).
func NewCapturedType(projection Projection, lower TypeId, status CaptureStatus, param TypeParamId) TypeId {
	return CapturedType(AllocCapturedConstructor(projection, lower, status, param), false)
}

// IsMarkedNullable is isMarkedNullable (it does not look into flexible bounds).
func (t TypeId) IsMarkedNullable() bool {
	tag := uint32(t) >> TypeIdTagShift
	if tag == TypeIdTagGlobal {
		d := t.data0()
		if nullableKinds>>d.Kind&1 != 0 {
			return d.Nullable
		}
		return d.Kind == KError && d.ErrNullable == BoolTrue
	}
	// The nullability is a bit of the id: bit 26 for tag 1, 24 for tag 2, and for tags 3-7 bit
	// 28 inverted (the nullable tags 4 and 6 are even).
	return (uint32(t)>>nullShift[tag]^nullFlip[tag])&1 != 0
}

var (
	nullShift = [16]uint8{1: typeVarNullableShift, 2: stubNullableShift, 3: 28, 4: 28, 5: 28, 6: 28, 7: 28}
	nullFlip  = [16]uint32{3: 1, 4: 1, 5: 1, 6: 1, 7: 1}
)

// nullableKinds are the kinds whose types carry a nullability flag.
const nullableKinds = 1<<KClass | 1<<KTypeParameter | 1<<KCaptured | 1<<KTypeVariable | 1<<KStub | 1<<KIntegerLiteral

// LowerBoundIfFlexible is the lower bound of a flexible type, t otherwise.
func (t TypeId) LowerBoundIfFlexible() TypeId {
	if t.Tag() != TypeIdTagGlobal {
		return t // flexible types are not tagged
	}
	if d := t.data0(); d.Kind == KFlexible || d.Kind == KDynamic {
		return d.Lower
	}
	return t
}

func (t TypeId) UpperBoundIfFlexible() TypeId {
	if t.Tag() != TypeIdTagGlobal {
		return t
	}
	if d := t.data0(); d.Kind == KFlexible || d.Kind == KDynamic {
		return d.Upper
	}
	return t
}

func (t TypeId) IsFlexible() bool {
	k := t.Kind()
	return k == KFlexible || k == KDynamic
}

func (t TypeId) IsError() bool { return t.Kind() == KError }

// ClassId is the class of a class-like type (after unwrapping flexibility and DNN); 0 for
// others.
func (t TypeId) ClassId() ClassId {
	t = t.LowerBoundIfFlexible()
	if t.IsDirect() {
		return 0
	}
	d := t.Data()
	switch d.Kind {
	case KClass:
		return d.Class
	case KDefinitelyNotNull:
		return d.Lower.ClassId()
	}
	return 0
}

// TypeArguments are the arguments of the lower bound's class type (empty for others).
func (t TypeId) TypeArguments() []Projection {
	l := t.LowerBoundIfFlexible()
	if tag := l.Tag(); tag != TypeIdTagGlobal && tag != TypeIdTagGeneric && tag != TypeIdTagGenericN {
		return nil
	}
	if d := l.Data(); d.Kind == KClass {
		return d.Args()
	}
	return nil
}

// RefinedTypeForDataFlowOrSelf is refinedTypeForDataFlowOrSelf.
func (t TypeId) RefinedTypeForDataFlowOrSelf() TypeId {
	if r := t.Attrs().RefinedTypeForDataFlow; r != 0 {
		return r
	}
	return t
}

// WithAttrs is the same type with replaced attributes.
func (t TypeId) WithAttrs(a *Attrs) TypeId {
	d := t.Value()
	if a == nil {
		a = &noAttrs
	}
	if d.Attrs().Equal(a) {
		return t
	}
	n := d.Spec()
	n.Attrs = a
	return Intern(n)
}

// WithMarkedNullable is withNullability for a type that carries a nullability flag; flexible
// and intersection types are handled by the type context.
func (t TypeId) WithMarkedNullable(nullable bool) TypeId {
	if t.IsMarkedNullable() == nullable {
		return t
	}
	switch t.Tag() {
	case TypeIdTagTypeVariable:
		return encodeTypeVariable(t.TypeVar(), nullable)
	case TypeIdTagStub:
		v, sub, _ := t.Stub()
		return encodeStub(v, nullable, sub)
	}
	d := t.Data().Spec()
	switch d.Kind {
	case KClass, KTypeParameter, KCaptured, KTypeVariable, KStub, KIntegerLiteral:
		d.Nullable = nullable
	case KError:
		d.ErrNullable = BoolFalse
		if nullable {
			d.ErrNullable = BoolTrue
		}
	default:
		panic("sema: WithMarkedNullable on " + RenderType(t))
	}
	return Intern(d)
}

func (t TypeId) String() string { return RenderType(t) }

// TypeCount is the number of interned types (for measurements).
func TypeCount() uint32 { return typeTable.next.Load() }
