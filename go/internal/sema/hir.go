package sema

// The part of the HIR (crates/ktrs_sema/src/hir.rs) that names, types and symbols use: source
// positions, node ids and declaration enums. The rest of the HIR comes with the raw builder.

// Src is a CST node id; SrcNone for synthetic nodes without source.
type Src uint32

const SrcNone Src = ^Src(0)

func (s Src) IsNone() bool { return s == SrcNone }

// SrcKind is KtSourceElementKind: Real nodes map 1:1 to their CST node.
type SrcKind uint8

const (
	SrcReal SrcKind = iota
	// SrcImplicit: no source at all (implicit type refs without source).
	SrcImplicit
	// The KtFakeSourceElementKinds of the raw builder.
	SrcImplicitTypeRef
	SrcDesugaredExpression
	SrcPrimaryReceiver
	SrcReceiverVariable
	SrcUnaryVariable
	SrcSecondGetReference
)

type Source struct {
	Src  Src
	Kind SrcKind
}

var SourceNone = Source{SrcNone, SrcImplicit}

func RealSource(n Src) Source { return Source{n, SrcReal} }

// FakeSource is a source of a desugared kind (SrcImplicitTypeRef ... SrcSecondGetReference).
func FakeSource(n Src, kind SrcKind) Source {
	if n.IsNone() {
		return SourceNone
	}
	return Source{n, kind}
}

func (s Source) WithKind(kind SrcKind) Source { return FakeSource(s.Src, kind) }

func (s Source) RealElement() Source {
	if s.Src.IsNone() {
		return SourceNone
	}
	return RealSource(s.Src)
}

func (s Source) IsReal() bool { return s.Kind == SrcReal }

// Arena ids of the HIR (0 is none).
type (
	DeclId    uint32
	ExprId    uint32
	TypeRefId uint32
	BodyId    uint32
	FileId    uint32
)

type Visibility uint8

const (
	Public Visibility = iota
	Protected
	Internal
	Private
	PrivateToThis
	LocalVisibility
	// PackagePrivate is Java package-private.
	PackagePrivate
	// ProtectedAndPackage is Java protected static / protected and package.
	ProtectedAndPackage
	UnknownVisibility
)

type Modality uint8

const (
	Final Modality = iota
	Sealed
	Open
	Abstract
)

type ClassKind uint8

const (
	KindClass ClassKind = iota
	KindInterface
	KindEnumClass
	KindEnumEntry
	KindAnnotationClass
	KindObject
)
