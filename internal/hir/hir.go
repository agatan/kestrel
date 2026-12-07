// Package hir is the HIR: the counterpart of the raw FIR tree (compiler/fir/tree in the Kotlin
// project). Port of crates/kestrel_sema/src/hir.rs.
//
// A File is built from the CST by the raw builder (package hir/rawbuilder, port of
// PsiRawFirBuilder), with the same desugarings as raw FIR. Raw HIR is immutable and shared
// between goroutines. Each executable body (function body, property initializer, default
// value, ...) is a separate Body arena so that body resolution can work on a private copy.
//
// Nodes live in flat arenas (Body.Exprs, Body.Decls, Body.TypeRefs) and refer to each other by
// id (sema.ExprId, ...: the slot plus one, 0 for none). The payload of a node kind is a typed
// struct behind an interface (ExprKind, DeclKind, TypeRefKind), the counterpart of a Rust enum
// variant.
package hir

import (
	"github.com/agatan/kestrel/internal/sema"
)

type (
	Src       = sema.Src
	Source    = sema.Source
	DeclId    = sema.DeclId
	ExprId    = sema.ExprId
	TypeRefId = sema.TypeRefId
	BodyId    = sema.BodyId
	FileId    = sema.FileId
)

// DeclRef is a reference from a node to a declaration: Local declarations live in the same
// arena as the referencing node; File declarations in the File arena.
type DeclRef struct {
	Id     DeclId
	IsFile bool
}

func LocalRef(id DeclId) DeclRef { return DeclRef{Id: id} }
func FileRef(id DeclId) DeclRef  { return DeclRef{Id: id, IsFile: true} }

// ---------------------------------------------------------------------------- diagnostics

type Diagnostic struct {
	Kind    DiagnosticKind
	Message string
	// Source is ConeDiagnosticWithSource.source (the label of ConeUnderscoreIsReserved /
	// ConeMultipleLabelsAreForbidden); SourceNone: reported on the error node's source.
	Source Source
}

func NewDiagnostic(kind DiagnosticKind, message string) Diagnostic {
	return Diagnostic{Kind: kind, Message: message, Source: sema.SourceNone}
}

func SyntaxDiagnostic(message string) Diagnostic { return NewDiagnostic(DiagSyntax, message) }

// ---------------------------------------------------------------------------- modifiers

// Modifiers are the declared modifiers (FirDeclarationStatus before STATUS phase resolution).
type Modifiers uint64

func (m Modifiers) Has(bit Modifiers) bool       { return m&bit != 0 }
func (m *Modifiers) Set(bit Modifiers)           { *m |= bit }
func (m Modifiers) With(bit Modifiers) Modifiers { return m | bit }

// Names are the names of the set bits (for dumps).
func (m Modifiers) Names() []string {
	var v []string
	for _, b := range modifierNames {
		if m.Has(b.bit) {
			v = append(v, b.name)
		}
	}
	return v
}

type Visibility = sema.Visibility
type Modality = sema.Modality
type ClassKind = sema.ClassKind

// ---------------------------------------------------------------------------- type refs

type TypeRef struct {
	Source      Source
	Kind        TypeRefKind
	Annotations []ExprId
	// Ty is FirResolvedTypeRef.coneType: set by body resolution on type refs of body arenas
	// (0: unresolved).
	Ty sema.TypeId
}

// TypeRefKind is one of the *TypeRef* payloads below.
type TypeRefKind interface{ isTypeRefKind() }

// ImplicitTypeRef is FirImplicitTypeRef: to be inferred.
type ImplicitTypeRef struct{}

// ImplicitBuiltinTypeRef is FirImplicitBuiltinTypeRef: a non-null builtin class type
// without source.
type ImplicitBuiltinTypeRef struct{ Class sema.ClassId }

// ImplicitNullableAnyTypeRef is FirImplicitNullableAnyTypeRef.
type ImplicitNullableAnyTypeRef struct{}

// UserTypeRef is FirUserTypeRef: `a.b.C<X>.D<Y>?`.
type UserTypeRef struct {
	Qualifier []QualifierPart
	Nullable  bool
}

// FunctionTypeRef is FirFunctionTypeRef.
type FunctionTypeRef struct {
	Receiver          sema.TypeRefId
	ContextParameters []sema.TypeRefId
	Parameters        []FunctionTypeParameter
	ReturnType        sema.TypeRefId
	IsSuspend         bool
	Nullable          bool
}

// IntersectionTypeRef is FirIntersectionTypeRef: `T & Any`.
type IntersectionTypeRef struct {
	Left, Right sema.TypeRefId
	Nullable    bool
}

// UnionTypeRef is FirUnionTypeRef (rich errors).
type UnionTypeRef struct {
	Types    []sema.TypeRefId
	Nullable bool
}

// DynamicTypeRef is FirDynamicTypeRef.
type DynamicTypeRef struct{ Nullable bool }

// GeneratedTypeRef is a FirResolvedTypeRef built by the raw builder: the non-null class type
// class<args>.
type GeneratedTypeRef struct {
	Class sema.ClassId
	Args  []sema.TypeRefId
}

// TypeParameterTypeRef is the ConeTypeParameterType of a declared type parameter.
type TypeParameterTypeRef struct{ Param DeclRef }

// ResolvedTypeRef is an already resolved type.
type ResolvedTypeRef struct{ Type sema.TypeId }

// ErrorTypeRef is FirErrorTypeRef; PartiallyResolved is the qualifier of an incomplete user
// type (`a.b.` -> `a.b`), 0 if none.
type ErrorTypeRef struct {
	Diagnostic        Diagnostic
	PartiallyResolved sema.TypeRefId
}

func (*ImplicitTypeRef) isTypeRefKind()            {}
func (*ImplicitBuiltinTypeRef) isTypeRefKind()     {}
func (*ImplicitNullableAnyTypeRef) isTypeRefKind() {}
func (*UserTypeRef) isTypeRefKind()                {}
func (*FunctionTypeRef) isTypeRefKind()            {}
func (*IntersectionTypeRef) isTypeRefKind()        {}
func (*UnionTypeRef) isTypeRefKind()               {}
func (*DynamicTypeRef) isTypeRefKind()             {}
func (*GeneratedTypeRef) isTypeRefKind()           {}
func (*TypeParameterTypeRef) isTypeRefKind()       {}
func (*ResolvedTypeRef) isTypeRefKind()            {}
func (*ErrorTypeRef) isTypeRefKind()               {}

type QualifierPart struct {
	Name          sema.Name
	Source        Source
	TypeArguments []TypeProjectionRef
}

type ProjectionKind uint8

const (
	ProjStar ProjectionKind = iota
	ProjInvariant
	ProjIn
	ProjOut
	// ProjPlaceholder is `_` in explicit call type arguments.
	ProjPlaceholder
)

// TypeProjectionRef is a written type argument (TypeRef is 0 for star and placeholder).
type TypeProjectionRef struct {
	Kind    ProjectionKind
	TypeRef sema.TypeRefId
	Source  Source
}

type FunctionTypeParameter struct {
	// Name is 0 when absent.
	Name    sema.Name
	TypeRef sema.TypeRefId
	Source  Source
}

// ---------------------------------------------------------------------------- annotations

type AnnotationUseSiteTarget uint8

const (
	TargetNone AnnotationUseSiteTarget = iota
	TargetField
	TargetFile
	TargetProperty
	TargetPropertyGetter
	TargetPropertySetter
	TargetReceiver
	TargetConstructorParameter
	TargetSetterParameter
	TargetPropertyDelegateField
	TargetAll
)

var useSiteTargetNames = [...]string{"", "Field", "File", "Property", "PropertyGetter", "PropertySetter", "Receiver",
	"ConstructorParameter", "SetterParameter", "PropertyDelegateField", "All"}

func (t AnnotationUseSiteTarget) String() string { return useSiteTargetNames[t] }

// ---------------------------------------------------------------------------- declarations

// DeclOrigin is the FirDeclarationOrigin of declarations created by the raw builder.
type DeclOrigin uint8

const (
	OriginSource DeclOrigin = iota
	// OriginDestructuringDeclarationContainer: non-local `<destruct>` containers.
	OriginDestructuringDeclarationContainer
	// OriginImplicitWhenSubject: `<when-subject>`.
	OriginImplicitWhenSubject
	// OriginDataClassMember: componentN, copy.
	OriginDataClassMember
	// OriginDelegateField: `$$delegate_N` of `: I by e`.
	OriginDelegateField
)

var declOriginNames = [...]string{"Source", "DestructuringDeclarationContainer", "ImplicitWhenSubject", "DataClassMember", "DelegateField"}

func (o DeclOrigin) String() string { return declOriginNames[o] }

type Decl struct {
	Source    Source
	Name      sema.Name
	Origin    DeclOrigin
	Modifiers Modifiers
	// Annotations are annotation calls (*AnnotationCall) in the owning arena.
	Annotations []ExprId
	Kind        DeclKind
}

// DeclKind is one of the declaration payloads below.
type DeclKind interface{ isDeclKind() }

// ClassDecl is FirRegularClass (IsAnonymousObject false) or FirAnonymousObject (an object
// literal or enum entry body).
type ClassDecl struct {
	IsAnonymousObject bool
	ClassId           sema.ClassId
	ClassKind         ClassKind
	// TypeParameters are the declared type parameters (including dangling `where` ones).
	TypeParameters []DeclId
	// OuterTypeParameters are FirOuterClassTypeParameterRefs (appendOuterTypeParameters).
	OuterTypeParameters []DeclRef
	ContextParameters   []DeclId
	// SuperTypes are superTypeRefs, including the implicit Any/Enum<E>/Annotation.
	SuperTypes []sema.TypeRefId
	// Declarations are the members in FIR order.
	Declarations []DeclId
	Companion    DeclId
	// DelegateFields is delegateFieldsMap: index in the super type list -> delegate field.
	DelegateFields []DelegateField
	IsLocal        bool
}

type DelegateField struct {
	Index uint32
	Field DeclId
}

// TypeAliasDecl is FirTypeAlias; OuterTypeParameters are those appendOuterTypeParameters adds
// to an inner or local type alias.
type TypeAliasDecl struct {
	TypeParameters      []DeclId
	OuterTypeParameters []DeclRef
	Expanded            sema.TypeRefId
	IsLocal             bool
}

// FunctionDecl is FirSimpleFunction.
type FunctionDecl struct {
	TypeParameters    []DeclId
	Receiver          *ReceiverParameter
	ContextParameters []DeclId
	ValueParameters   []DeclId
	ReturnType        sema.TypeRefId
	Body              *Code
	// HasExpressionBody: `fun f() = expr`.
	HasExpressionBody bool
	IsLocal           bool
	Contract          *ContractDescription
}

// ContractDescription is FirContractDescription: Raw (FirRawContractDescription, `contract
// [effects]`) or legacy (FirLegacyRawContractDescription, the leading `contract { }` call of
// the body with an optional diagnostic).
type ContractDescription struct {
	IsLegacy bool
	// Raw:
	Source  Source
	Effects []Code
	// Legacy:
	ContractCall  ExprId
	HasDiagnostic bool
	Diagnostic    DiagnosticKind
}

type ReceiverParameter struct {
	TypeRef     sema.TypeRefId
	Source      Source
	Annotations []ExprId
}

// ConstructorDecl is FirConstructor / FirPrimaryConstructor / FirErrorPrimaryConstructor.
type ConstructorDecl struct {
	IsPrimary bool
	// IsError: FirErrorPrimaryConstructor (ConeNoConstructorError).
	IsError bool
	// TypeParameters are always empty (FirConstructedClassTypeParameterRef).
	TypeParameters    []DeclId
	ContextParameters []DeclId
	ValueParameters   []DeclId
	ReturnType        sema.TypeRefId
	// DelegatedCall is FirDelegatedConstructorCall (implicit super() included).
	DelegatedCall *Code
	Body          *Code
	Contract      *ContractDescription
	IsLocal       bool
}

// PropertyDecl is FirProperty (member, top-level or local variable).
type PropertyDecl struct {
	IsVar             bool
	TypeParameters    []DeclId
	Receiver          *ReceiverParameter
	ContextParameters []DeclId
	ReturnType        sema.TypeRefId
	Initializer       *Code
	// Delegate is `by expr` (a WrappedDelegate expression).
	Delegate     *Code
	Getter       DeclId
	Setter       DeclId
	BackingField DeclId
	IsLocal      bool
	// FromParameter: generated from a primary constructor val parameter (same arena).
	FromParameter DeclId
	// IsDestructuringContainer: isDestructuringDeclarationContainerVariable (`<destruct>`).
	IsDestructuringContainer bool
	// DestructuringContainer: of non-local destructuring entries.
	DestructuringContainer DeclId
	IsCatchParameter       bool
	IsForLoopParameter     bool
	// ComponentFunction is componentFunctionSymbol of data class properties.
	ComponentFunction DeclId
}

// AccessorDecl is FirPropertyAccessor (FirDefaultPropertyAccessor when IsDefault).
type AccessorDecl struct {
	IsGetter          bool
	ValueParameters   []DeclId
	ReturnType        sema.TypeRefId
	Body              *Code
	HasExpressionBody bool
	IsDefault         bool
	Contract          *ContractDescription
}

// BackingFieldDecl is FirBackingField (FirDefaultPropertyBackingField when IsDefault).
type BackingFieldDecl struct {
	TypeRef     sema.TypeRefId
	Initializer *Code
	IsVar       bool
	IsDefault   bool
}

// FieldDecl is FirField (supertype delegation field `$$delegate_N`).
type FieldDecl struct {
	TypeRef     sema.TypeRefId
	Initializer Code
}

// ValueParameterKind is FirValueParameterKind.
type ValueParameterKind uint8

const (
	ParamRegular ValueParameterKind = iota
	ParamContextParameter
	ParamLegacyContextReceiver
)

var valueParameterKindNames = [...]string{"Regular", "ContextParameter", "LegacyContextReceiver"}

func (k ValueParameterKind) String() string { return valueParameterKindNames[k] }

type ValueParameterDecl struct {
	TypeRef       sema.TypeRefId
	DefaultValue  *Code
	IsVararg      bool
	IsCrossinline bool
	IsNoinline    bool
	Kind          ValueParameterKind
	// ValOrVar: `val`/`var` in a primary constructor (HasValOrVar; IsVar for var).
	HasValOrVar bool
	IsVar       bool
}

type TypeParameterDecl struct {
	Bounds    []sema.TypeRefId
	IsReified bool
	Variance  sema.Variance
	// ConstraintAnnotations are error annotation calls from where clauses.
	ConstraintAnnotations []ExprId
}

// EnumEntryDecl is FirEnumEntry; the initializer is an AnonymousObject expression when the
// entry has arguments, annotations or a body (or the class has no default constructor).
type EnumEntryDecl struct {
	ReturnType  sema.TypeRefId
	Initializer *Code
}

// AnonymousInitializerDecl is FirAnonymousInitializer (`init {}`).
type AnonymousInitializerDecl struct{ Body *Code }

// AnonymousFunctionDecl is FirAnonymousFunction (lambda or `fun() {}` expression).
type AnonymousFunctionDecl struct {
	IsLambda          bool
	Label             *Label
	Receiver          *ReceiverParameter
	ContextParameters []DeclId
	ValueParameters   []DeclId
	// HasExplicitParameterList: lambdas with `->`.
	HasExplicitParameterList bool
	ReturnType               sema.TypeRefId
	TypeParameters           []DeclId
	Body                     *Code
	HasExpressionBody        bool
	Contract                 *ContractDescription
	// IsTrailingLambdaOnNewLine is KtLambdaExpression.isTrailingLambdaOnNewLine.
	IsTrailingLambdaOnNewLine bool
	// Resolved is set by body resolution.
	Resolved *ResolvedAnonymousFunction
}

// DanglingModifierListDecl is FirDanglingModifierList.
type DanglingModifierListDecl struct{ ContextParameters []DeclId }

func (*ClassDecl) isDeclKind()                {}
func (*TypeAliasDecl) isDeclKind()            {}
func (*FunctionDecl) isDeclKind()             {}
func (*ConstructorDecl) isDeclKind()          {}
func (*PropertyDecl) isDeclKind()             {}
func (*AccessorDecl) isDeclKind()             {}
func (*BackingFieldDecl) isDeclKind()         {}
func (*FieldDecl) isDeclKind()                {}
func (*ValueParameterDecl) isDeclKind()       {}
func (*TypeParameterDecl) isDeclKind()        {}
func (*EnumEntryDecl) isDeclKind()            {}
func (*AnonymousInitializerDecl) isDeclKind() {}
func (*AnonymousFunctionDecl) isDeclKind()    {}
func (*DanglingModifierListDecl) isDeclKind() {}

// ResolvedAnonymousFunction is the resolved state of a FirAnonymousFunction beyond its
// symbol's signature.
type ResolvedAnonymousFunction struct {
	// InvocationKind is from the callee's contract (HasInvocationKind).
	HasInvocationKind bool
	InvocationKind    InvocationKind
	InlineStatus      InlineStatus
	// LambdaArgumentParent: the call (same arena) this lambda is an argument of (0: none).
	LambdaArgumentParent ExprId
	FunctionType         sema.TypeId
	// ImplicitIt: `it` created by resolution (0: none).
	ImplicitIt DeclId
	// AnalyzedReturnType is the expected return type the lambda was analyzed with (0: none):
	// the results writer replaces the return type ref (with the lambda's source) when the final
	// return type differs from it.
	AnalyzedReturnType sema.TypeId
}

// InvocationKind are the EventOccurrencesRange values an invocationKind can take.
type InvocationKind uint8

const (
	AtMostOnce InvocationKind = iota
	ExactlyOnce
	AtLeastOnce
	UnknownInvocation
)

type InlineStatus uint8

const (
	InlineStatusInline InlineStatus = iota
	InlineStatusNoInline
	InlineStatusCrossInline
	InlineStatusUnknown
)

// Label is FirLabel.
type Label struct {
	Name   sema.Name
	Source Source
}
