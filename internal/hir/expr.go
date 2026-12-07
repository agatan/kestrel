package hir

import (
	"fmt"

	"github.com/agatan/kestrel/internal/sema"
)

type Expr struct {
	Source Source
	Kind   ExprKind
	// Ty is coneTypeOrNull: 0 in raw HIR and for statements that are not expressions.
	Ty sema.TypeId
}

// ExprKind is one of the expression payloads below.
type ExprKind interface{ isExprKind() }

// LiteralKind is ConstantValueKind.
type LiteralKind uint8

const (
	LitNull LiteralKind = iota
	LitBoolean
	LitChar
	LitByte
	LitShort
	LitInt
	LitLong
	LitUnsignedByte
	LitUnsignedShort
	LitUnsignedInt
	LitUnsignedLong
	// LitIntegerLiteral: integer literal without suffix.
	LitIntegerLiteral
	// LitUnsignedIntegerLiteral: unsigned literal without L suffix.
	LitUnsignedIntegerLiteral
	LitFloat
	LitDouble
	LitString
	LitError
)

var literalKindNames = [...]string{"Null", "Boolean", "Char", "Byte", "Short", "Int", "Long", "UnsignedByte", "UnsignedShort",
	"UnsignedInt", "UnsignedLong", "IntegerLiteral", "UnsignedIntegerLiteral", "Float", "Double", "String", "Error"}

func (k LiteralKind) String() string { return literalKindNames[k] }

type LiteralValueKind uint8

const (
	ValNull LiteralValueKind = iota
	ValBool
	ValChar
	// ValInteger: unsigned literals keep their bit pattern.
	ValInteger
	ValFloat
	ValDouble
	ValString
)

// LiteralValue: Bool and Char in I (Char a code point), Integer in I, Float in F (a float32
// value), Double in F, String in S.
type LiteralValue struct {
	Kind LiteralValueKind
	I    int64
	F    float64
	S    string
}

// Reference is the FirReference of a qualified access (raw and resolved forms).
type Reference struct {
	Kind RefKind
	Name sema.Name
	// HasName: the name is set (Error references may have none).
	HasName bool
	Source  Source
	// Target: RefResolved; Property: RefDelegateField.
	Target DeclRef
	// Label: RefThis, RefSuper (0: none).
	Label sema.Name
	// SuperType: RefSuper (implicit when not written).
	SuperType TypeRefId
	// ImplicitThis: RefImplicitThis.
	ImplicitThis ImplicitThisTarget
	// Symbol: RefToSymbol.
	Symbol SymbolRef
	// Diagnostic: RefError.
	Diagnostic *Diagnostic
	// Resolved forms (body resolution).
	Candidate      CandidateId
	ConeDiagnostic ConeDiagnosticId
	ResolvedSymbol ResolvedSymbol
	ResolvedKind   ResolvedReferenceKind
	ResolvedError  *ResolvedErrorReference
	BoundThis      *BoundThis
}

type RefKind uint8

const (
	// RefNamed is FirSimpleNamedReference.
	RefNamed RefKind = iota
	// RefResolved is a FirResolvedNamedReference to a declaration created by the raw builder.
	RefResolved
	// RefThis is FirExplicitThisReference.
	RefThis
	// RefImplicitThis is FirImplicitThisReference bound to the extension receiver of the
	// property being built or to a class (delegated property accessors).
	RefImplicitThis
	// RefSuper is FirExplicitSuperReference.
	RefSuper
	// RefDelegateField is FirDelegateFieldReference of the property Target.
	RefDelegateField
	// RefToSymbol is a reference to an already known symbol (generated code).
	RefToSymbol
	// RefError is FirErrorNamedReference.
	RefError
	// RefWithCandidate is FirNamedReferenceWithCandidate (ConeDiagnostic 0) /
	// FirErrorReferenceWithCandidate.
	RefWithCandidate
	// RefResolvedNamed is FirResolvedNamedReference and its subclasses.
	RefResolvedNamed
	// RefResolvedError is FirResolvedErrorReference.
	RefResolvedError
	// RefConeError is a FirErrorNamedReference created by resolution.
	RefConeError
	// RefBoundThis is FirThisReference after resolution.
	RefBoundThis
)

func NamedRef(name sema.Name, source Source) Reference {
	return Reference{Kind: RefNamed, Name: name, HasName: true, Source: source}
}

func ResolvedRef(name sema.Name, target DeclRef, source Source) Reference {
	return Reference{Kind: RefResolved, Name: name, HasName: true, Target: target, Source: source}
}

func ErrorRef(name sema.Name, hasName bool, d Diagnostic, source Source) Reference {
	return Reference{Kind: RefError, Name: name, HasName: hasName, Diagnostic: &d, Source: source}
}

type ResolvedErrorReference struct {
	Name       sema.Name
	Symbol     ResolvedSymbol
	Diagnostic ConeDiagnosticId
	Source     Source
}

type BoundThis struct {
	Label sema.Name
	// Bound is boundSymbol (HasBound false when unresolved: Diagnostic is then set).
	HasBound   bool
	Bound      ThisOwner
	IsImplicit bool
	Diagnostic ConeDiagnosticId
	Source     Source
}

type ResolvedSymbolKind uint8

const (
	SymCallable ResolvedSymbolKind = iota
	SymClass
	SymTypeParameter
)

// ResolvedSymbol is the FirBasedSymbol a resolved reference points to.
type ResolvedSymbol struct {
	Kind      ResolvedSymbolKind
	Callable  sema.CallableSymbol
	Class     sema.ClassSymbol
	TypeParam sema.TypeParamId
}

// ResolvedReferenceKind is which FirResolvedNamedReference subclass a resolved reference is.
type ResolvedReferenceKind struct {
	Kind                   ResolvedRefSubclass
	HasVisibleBackingField bool
}

type ResolvedRefSubclass uint8

const (
	RefPlain ResolvedRefSubclass = iota
	RefPropertyFromParameter
	RefPropertyWithExplicitBackingField
	RefCallable
)

type InaccessibleReceiverKind uint8

const (
	InaccessibleSecondaryConstructor InaccessibleReceiverKind = iota
	InaccessibleOuterClassOfNonInner
	InaccessibleClassHeader
)

// ProducesApplicableCandidate is producesApplicableCandidate.
func (k InaccessibleReceiverKind) ProducesApplicableCandidate() bool {
	return k == InaccessibleSecondaryConstructor
}

type ThisOwnerKind uint8

const (
	ThisClass ThisOwnerKind = iota
	ThisExtensionReceiver
	ThisContextReceiver
)

// ThisOwner is FirThisOwnerSymbol: what `this` is bound to.
type ThisOwner struct {
	Kind     ThisOwnerKind
	Class    sema.ClassSymbol
	Callable sema.CallableSymbol
	Index    uint32
}

// CandidateId is a handle of a call candidate in the resolution's candidate storage.
type CandidateId uint32

// ConeDiagnosticId is a handle of a ConeDiagnostic of the resolved body (0: none).
type ConeDiagnosticId uint32

// ResolvedAccess are the resolution results of a qualified access / call / delegated
// constructor call.
type ResolvedAccess struct {
	DispatchReceiver  ExprId
	ExtensionReceiver ExprId
	ContextArguments  []ExprId
	TypeArguments     []sema.Projection
	// ArgumentMapping is FirResolvedArgumentList (HasArgumentMapping false for property
	// accesses and unresolved calls).
	HasArgumentMapping  bool
	ArgumentMapping     []MappedArgument
	NonFatalDiagnostics []ConeDiagnosticId
}

type MappedArgument struct {
	Expr      ExprId
	Parameter uint32
}

type SmartcastStability uint8

const (
	StableValue SmartcastStability = iota
	ExpectProperty
	PropertyWithGetter
	AlienPublicProperty
	CapturedVariable
	MutableProperty
	DelegatedProperty
)

var stabilityStrings = [...]string{"stable val", "expect property", "custom getter", "alien public", "captured var", "member", "delegate"}

func (s SmartcastStability) String() string { return stabilityStrings[s] }

// Description is SmartcastStability.description.
func (s SmartcastStability) Description() string {
	switch s {
	case PropertyWithGetter:
		return "property that has an open or custom getter"
	case AlienPublicProperty:
		return "public API property declared in different module"
	case CapturedVariable:
		return "local variable that is mutated in a capturing closure"
	case MutableProperty:
		return "mutable property that could be mutated concurrently"
	case DelegatedProperty:
		return "delegated property"
	}
	return s.String()
}

type SmartcastLowerTypeKind uint8

const (
	LowerCone SmartcastLowerTypeKind = iota
	LowerSymbol
	LowerBooleanLiteral
)

// SmartcastLowerType is an element of lowerTypesFromSmartCast (DfaType).
type SmartcastLowerType struct {
	Kind   SmartcastLowerTypeKind
	Type   sema.TypeId
	Symbol ResolvedSymbol
	Bool   bool
}

type FunctionConversionKind uint8

const (
	SamConversion FunctionConversionKind = iota
	SuspendConversion
)

type ExhaustivenessKind uint8

const (
	ProperlyExhaustive ExhaustivenessKind = iota
	RedundantlyExhaustive
	ExhaustiveAsNothing
	NotExhaustive
)

type ExhaustivenessStatus struct {
	Kind        ExhaustivenessKind
	Reasons     []WhenMissingCase
	SubjectType sema.TypeId
}

func (s *ExhaustivenessStatus) IsExhaustive() bool { return s.Kind != NotExhaustive }

type WhenMissingCaseKind uint8

const (
	MissingUnknown WhenMissingCaseKind = iota
	MissingNull
	MissingBoolean
	MissingIsTypeCheck
	MissingEnumCheck
)

type WhenMissingCase struct {
	Kind        WhenMissingCaseKind
	Bool        bool
	ClassId     sema.ClassId
	IsSingleton bool
	NumTypeArgs uint32
	Callable    sema.CallableId
}

// ResolvedAnnotation are the resolution results of an annotation call.
type ResolvedAnnotation struct {
	Callee          Reference
	ArgumentMapping []NamedArgumentExpr
	Ty              sema.TypeId
}

type NamedArgumentExpr struct {
	Name sema.Name
	Expr ExprId
}

type ImplicitThisTarget struct {
	// IsClass: Class; else the extension receiver of the property Property.
	IsClass  bool
	Property DeclRef
	Class    sema.ClassId
}

// SymbolRef is an opaque reference to a global symbol.
type SymbolRef uint32

type Argument struct {
	// Source of the named/spread wrapper; for positional arguments the expression's.
	Source Source
	Kind   ArgumentKind
	// Name: ArgNamed, ArgNamedSpread.
	Name sema.Name
	Expr ExprId
}

type ArgumentKind uint8

const (
	ArgPositional ArgumentKind = iota
	ArgNamed
	ArgSpread
	ArgNamedSpread
	// ArgTrailingLambda: `f() { }`.
	ArgTrailingLambda
)

// CallOrigin is FirFunctionCallOrigin.
type CallOrigin uint8

const (
	OriginRegular CallOrigin = iota
	OriginOperator
	OriginInfix
)

var callOriginNames = [...]string{"Regular", "Operator", "Infix"}

func (o CallOrigin) String() string { return callOriginNames[o] }

type TypeOperator uint8

const (
	OpIs TypeOperator = iota
	OpNotIs
	OpAs
	OpSafeAs
)

type EqualityOperator uint8

const (
	OpEq EqualityOperator = iota
	OpNotEq
	OpIdentity
	OpNotIdentity
)

type ComparisonOperator uint8

const (
	OpLt ComparisonOperator = iota
	OpGt
	OpLtEq
	OpGtEq
)

type AugmentedOperator uint8

const (
	OpPlusAssign AugmentedOperator = iota
	OpMinusAssign
	OpTimesAssign
	OpDivAssign
	OpRemAssign
)

// SafeCallKind is FirSafeCallKind.
type SafeCallKind uint8

const (
	NullSafe SafeCallKind = iota
	ErrorSafe
)

// Stmt is an expression or a declaration of a block.
type Stmt struct {
	IsDecl bool
	Expr   ExprId
	Decl   DeclId
}

func ExprStmt(e ExprId) Stmt { return Stmt{Expr: e} }
func DeclStmt(d DeclId) Stmt { return Stmt{IsDecl: true, Decl: d} }

type WhenBranch struct {
	Source Source
	// Condition; an ElseIfTrue expression for else branches without guard.
	Condition ExprId
	// Result is the branch body (a Block).
	Result   ExprId
	HasGuard bool
}

type Catch struct {
	Source Source
	// Parameter is a local property with IsCatchParameter.
	Parameter DeclId
	Block     ExprId
}

type LoopTargetKind uint8

const (
	// LoopTargetLoop: a While/DoWhile loop in the same arena.
	LoopTargetLoop LoopTargetKind = iota
	// LoopTargetError: bound to an error loop with Diagnostic.
	LoopTargetError
)

// LoopTarget is the target of break/continue (FirLoopTarget).
type LoopTarget struct {
	Kind       LoopTargetKind
	Loop       ExprId
	Diagnostic DiagnosticKind
}

type ReturnTargetKind uint8

const (
	// ReturnFunction: a named function, accessor or constructor.
	ReturnFunction ReturnTargetKind = iota
	// ReturnAnonymousFunction: a lambda or `fun() {}`.
	ReturnAnonymousFunction
	// ReturnError: bound to an error function with Diagnostic.
	ReturnError
)

// ReturnTarget is the target of return (FirFunctionTarget).
type ReturnTarget struct {
	Kind       ReturnTargetKind
	Function   DeclRef
	Diagnostic DiagnosticKind
}

// ---------------------------------------------------------------------------- expression kinds

// Literal is FirLiteralExpression; Prefix is the interpolation prefix of string literals
// (HasPrefix).
type Literal struct {
	Kind      LiteralKind
	Value     LiteralValue
	HasPrefix bool
	Prefix    string
}

// StringConcatenation is FirStringConcatenationCall (templates; folded `"a" + "b"`).
type StringConcatenation struct {
	Arguments           []ExprId
	InterpolationPrefix string
	IsFoldedStrings     bool
}

// QualifiedAccess is FirPropertyAccessExpression (also simple names, this, super).
type QualifiedAccess struct {
	Callee           Reference
	ExplicitReceiver ExprId
	TypeArguments    []TypeProjectionRef
	Resolved         *ResolvedAccess
}

// Call is FirFunctionCall / FirImplicitInvokeCall.
type Call struct {
	Callee           Reference
	ExplicitReceiver ExprId
	TypeArguments    []TypeProjectionRef
	Arguments        []Argument
	Origin           CallOrigin
	// IsImplicitInvoke: FirImplicitInvokeCall (`expr(args)` -> `expr.invoke(args)`).
	IsImplicitInvoke bool
	// IsCallWithExplicitReceiver is FirImplicitInvokeCall.isCallWithExplicitReceiver.
	IsCallWithExplicitReceiver bool
	Resolved                   *ResolvedAccess
}

// ComponentCall is FirComponentCall (componentN() of a positional destructuring).
type ComponentCall struct {
	Callee                     Reference
	Receiver                   ExprId
	Index                      uint32
	InitializerName            sema.Name
	IsShortFormWithParentheses bool
	Resolved                   *ResolvedAccess
}

// Block is FirBlock / FirSingleExpressionBlock.
type Block struct{ Statements []Stmt }

// When is FirWhenExpression (also if).
type When struct {
	SubjectVariable  DeclId
	Branches         []WhenBranch
	UsedAsExpression bool
	Exhaustiveness   *ExhaustivenessStatus
}

// WhenSubject is FirWhenSubjectExpression (Variable 0 without subject).
type WhenSubject struct{ Variable DeclId }

// ElseIfTrue is FirElseIfTrueCondition.
type ElseIfTrue struct{}

type Try struct {
	Block   ExprId
	Catches []Catch
	Finally ExprId
}

type While struct {
	Label     *Label
	Condition ExprId
	Block     ExprId
}

type DoWhile struct {
	Label     *Label
	Condition ExprId
	Block     ExprId
}

type Break struct{ Target LoopTarget }
type Continue struct{ Target LoopTarget }

// Return is FirReturnExpression; Target is resolved by the raw builder.
type Return struct {
	Target ReturnTarget
	Result ExprId
}

type Throw struct{ Exception ExprId }

// Assignment is FirVariableAssignment.
type Assignment struct{ LValue, RValue ExprId }

// AugmentedAssignment is FirAugmentedAssignment.
type AugmentedAssignment struct {
	Op       AugmentedOperator
	Lhs, Rhs ExprId
}

// IndexedAccessAugmentedAssignment is FirIndexedAccessAugmentedAssignment (`a[i] += b`).
type IndexedAccessAugmentedAssignment struct {
	Op                AugmentedOperator
	LhsGetCall, Rhs   ExprId
	ArrayAccessSource Source
}

// IncrementDecrement is FirIncrementDecrementExpression.
type IncrementDecrement struct {
	IsPrefix        bool
	OperationName   sema.Name
	Expression      ExprId
	OperationSource Source
}

// TypeOperatorCall is FirTypeOperatorCall.
type TypeOperatorCall struct {
	Op       TypeOperator
	Argument ExprId
	TypeRef  TypeRefId
}

// Equality is FirEqualityOperatorCall.
type Equality struct {
	Op          EqualityOperator
	Left, Right ExprId
}

// Comparison is FirComparisonExpression (CompareToCall is a.compareTo(b)).
type Comparison struct {
	Op            ComparisonOperator
	CompareToCall ExprId
}

// BooleanOperator is FirBooleanOperatorExpression.
type BooleanOperator struct {
	IsAnd       bool
	Left, Right ExprId
}

type Elvis struct{ Lhs, Rhs ExprId }

// SafeCall is FirSafeCallExpression: receiver?.selector; the selector refers to the receiver
// via Subject (a CheckedSafeCallSubject).
type SafeCall struct {
	Receiver, Subject, Selector ExprId
	Kind                        SafeCallKind
}

// CheckedSafeCallSubject is FirCheckedSafeCallSubject.
type CheckedSafeCallSubject struct{ OriginalReceiver ExprId }

// CheckNotNull is FirCheckNotNullCall (`a!!`).
type CheckNotNull struct{ Argument ExprId }

// AnonymousFunctionExpr is FirAnonymousFunctionExpression.
type AnonymousFunctionExpr struct{ Decl DeclId }

// AnonymousObjectExpr is FirAnonymousObjectExpression.
type AnonymousObjectExpr struct{ Decl DeclId }

// CallableReference is FirCallableReferenceAccess: `a::b`, `::b`, `A::b`.
type CallableReference struct {
	Callee               Reference
	ExplicitReceiver     ExprId
	HasQuestionMarkAtLhs bool
	TypeArguments        []TypeProjectionRef
	// ErrorArguments are the arguments of the invalid `::foo(args)` syntax (HasErrorArguments).
	HasErrorArguments bool
	ErrorArguments    []ExprId
	Resolved          *ResolvedAccess
}

// GetClass is FirGetClassCall: A::class / expr::class.
type GetClass struct{ Argument ExprId }

// ResolvedQualifierExpr is FirResolvedQualifier / FirErrorResolvedQualifier.
type ResolvedQualifierExpr struct{ Q *ResolvedQualifier }

// CollectionLiteral is FirCollectionLiteral (`[a, b]`).
type CollectionLiteral struct{ Elements []ExprId }

// DelegatedConstructorCall is FirDelegatedConstructorCall.
type DelegatedConstructorCall struct {
	IsThis          bool
	ConstructedType TypeRefId
	// SuperType is 1 + the index in the containing class's SuperTypes of the super type ref an
	// implicit super call's constructedTypeRef was replaced with (transformDelegatedConstructorCall
	// shares the class's FirResolvedTypeRef); 0: none.
	SuperType    uint32
	Callee       Reference
	CalleeSource Source
	Arguments    []Argument
	Resolved     *ResolvedAccess
}

// MultiDelegatedConstructorCall is FirMultiDelegatedConstructorCall.
type MultiDelegatedConstructorCall struct{ Calls []ExprId }

// AnnotationCall is FirAnnotationCall / FirErrorAnnotationCall (Error set). The arguments
// live in the body arena ArgumentsBody.
type AnnotationCall struct {
	UseSiteTarget AnnotationUseSiteTarget
	TypeRef       TypeRefId
	Callee        sema.Name
	CalleeSource  Source
	Arguments     []Argument
	ArgumentsBody BodyId
	TypeArguments []TypeProjectionRef
	Error         *Diagnostic
	Resolved      *ResolvedAnnotation
}

// WrappedDelegate is FirWrappedDelegateExpression (`by expr`).
type WrappedDelegate struct{ Expression, ProvideDelegateCall ExprId }

// DesugaredAssignmentValueReference is FirDesugaredAssignmentValueReferenceExpression.
type DesugaredAssignmentValueReference struct{ Expression ExprId }

// Unit is FirUnitExpression (implicit Unit).
type Unit struct{}

// Stub is FirExpressionStub.
type Stub struct{}

// QualifiedErrorAccess is FirQualifiedErrorAccessExpression (`a.<error>`).
type QualifiedErrorAccess struct {
	Receiver, Selector ExprId
	Diagnostic         Diagnostic
}

// ErrorExpr is FirErrorExpression; Expression / NonExpression keep the wrapped element.
type ErrorExpr struct {
	Diagnostic       Diagnostic
	Expression       ExprId
	HasNonExpression bool
	NonExpression    Stmt
}

// SmartCast is FirSmartCastExpression (created by body resolution).
type SmartCast struct {
	Original                            ExprId
	SmartcastType                       sema.TypeId
	SmartcastTypeWithoutNullableNothing sema.TypeId
	UpperTypes                          []sema.TypeId
	LowerTypes                          []SmartcastLowerType
	Stability                           SmartcastStability
}

// VarargArguments is FirVarargArgumentsExpression.
type VarargArguments struct {
	Arguments   []ExprId
	ElementType sema.TypeId
}

// FunctionTypeConversion is FirFunctionTypeConversionExpression.
type FunctionTypeConversion struct {
	Expression ExprId
	Kind       FunctionConversionKind
}

// ResolvedReifiedParameterReference is FirResolvedReifiedParameterReference.
type ResolvedReifiedParameterReference struct{ Param sema.TypeParamId }

// InaccessibleReceiver is FirInaccessibleReceiverExpression.
type InaccessibleReceiver struct {
	Bound ThisOwner
	Kind  InaccessibleReceiverKind
}

// IntegerLiteralOperatorCall marks Call as an operator on integer literals.
type IntegerLiteralOperatorCall struct{ Call ExprId }

func (*Literal) isExprKind()                           {}
func (*StringConcatenation) isExprKind()               {}
func (*QualifiedAccess) isExprKind()                   {}
func (*Call) isExprKind()                              {}
func (*ComponentCall) isExprKind()                     {}
func (*Block) isExprKind()                             {}
func (*When) isExprKind()                              {}
func (*WhenSubject) isExprKind()                       {}
func (*ElseIfTrue) isExprKind()                        {}
func (*Try) isExprKind()                               {}
func (*While) isExprKind()                             {}
func (*DoWhile) isExprKind()                           {}
func (*Break) isExprKind()                             {}
func (*Continue) isExprKind()                          {}
func (*Return) isExprKind()                            {}
func (*Throw) isExprKind()                             {}
func (*Assignment) isExprKind()                        {}
func (*AugmentedAssignment) isExprKind()               {}
func (*IndexedAccessAugmentedAssignment) isExprKind()  {}
func (*IncrementDecrement) isExprKind()                {}
func (*TypeOperatorCall) isExprKind()                  {}
func (*Equality) isExprKind()                          {}
func (*Comparison) isExprKind()                        {}
func (*BooleanOperator) isExprKind()                   {}
func (*Elvis) isExprKind()                             {}
func (*SafeCall) isExprKind()                          {}
func (*CheckedSafeCallSubject) isExprKind()            {}
func (*CheckNotNull) isExprKind()                      {}
func (*AnonymousFunctionExpr) isExprKind()             {}
func (*AnonymousObjectExpr) isExprKind()               {}
func (*CallableReference) isExprKind()                 {}
func (*GetClass) isExprKind()                          {}
func (*ResolvedQualifierExpr) isExprKind()             {}
func (*CollectionLiteral) isExprKind()                 {}
func (*DelegatedConstructorCall) isExprKind()          {}
func (*MultiDelegatedConstructorCall) isExprKind()     {}
func (*AnnotationCall) isExprKind()                    {}
func (*WrappedDelegate) isExprKind()                   {}
func (*DesugaredAssignmentValueReference) isExprKind() {}
func (*Unit) isExprKind()                              {}
func (*Stub) isExprKind()                              {}
func (*QualifiedErrorAccess) isExprKind()              {}
func (*ErrorExpr) isExprKind()                         {}
func (*SmartCast) isExprKind()                         {}
func (*VarargArguments) isExprKind()                   {}
func (*FunctionTypeConversion) isExprKind()            {}
func (*ResolvedReifiedParameterReference) isExprKind() {}
func (*InaccessibleReceiver) isExprKind()              {}
func (*IntegerLiteralOperatorCall) isExprKind()        {}

// ResolvedQualifier is FirResolvedQualifier / FirErrorResolvedQualifier.
type ResolvedQualifier struct {
	Package                             sema.FqName
	ClassId                             sema.ClassId
	Symbol                              sema.ClassSymbol
	AccessedObject                      sema.ClassSymbol
	ExplicitParent                      ExprId
	IsNullableLhsForCallableReference   bool
	ResolvedLhsTypeForCallableReference sema.TypeId
	ResolvedToCompanionObject           bool
	TypeArguments                       []sema.Projection
	TypeArgumentRefs                    []TypeProjectionRef
	NonFatalDiagnostics                 []ConeDiagnosticId
	Error                               ConeDiagnosticId
}

// ---------------------------------------------------------------------------- arenas

// Body is the arena of one non-local executable body together with everything nested in it.
// Ids are relative to the arena that contains the node.
type Body struct {
	Exprs    []Expr
	TypeRefs []TypeRef
	Decls    []Decl
	// ExprAnnotations are the annotations of annotated expressions / statements (a side
	// table: almost no expression has any).
	ExprAnnotations map[ExprId][]ExprId
	// Released: the arena was released once its file was done (body.Phase.TryEvict); reading
	// it is a bug.
	Released bool
}

func (b *Body) Expr(id ExprId) *Expr          { return &b.Exprs[id.Idx()] }
func (b *Body) Decl(id DeclId) *Decl          { return &b.Decls[id.Idx()] }
func (b *Body) TypeRef(id TypeRefId) *TypeRef { return &b.TypeRefs[id.Idx()] }

// Annotations are the annotations of expression id (usually none).
func (b *Body) Annotations(id ExprId) []ExprId { return b.ExprAnnotations[id] }

// Code is executable code: the root expression within a body arena.
type Code struct {
	Body BodyId
	Root ExprId
}

type Import struct {
	Source Source
	// FqName is 0 when the imported reference is malformed.
	FqName      sema.FqName
	IsAllUnder  bool
	Alias       sema.Name
	AliasSource Source
}

// File is one source file. Its own arena (Arena) holds the non-local declarations, their type
// references and the expressions outside bodies.
type File struct {
	Id              FileId
	Package         sema.FqName
	PackageSource   Source
	Imports         []Import
	FileAnnotations []ExprId
	// Declarations are the top-level declarations.
	Declarations []DeclId
	Arena        Body
	Bodies       []Body
}

// ReleasableBodies are the function, constructor and anonymous initializer bodies of the file
// (not those of functions with a legacy contract): the arenas nothing reads once the file is
// done (body.Phase.TryEvict releases them).
func (f *File) ReleasableBodies() []sema.BodyId {
	var out []sema.BodyId
	for i := range f.Arena.Decls {
		var code *Code
		switch k := f.Arena.Decls[i].Kind.(type) {
		case *FunctionDecl:
			if k.Contract == nil {
				code = k.Body
			}
		case *ConstructorDecl:
			if k.Contract == nil {
				code = k.Body
			}
		case *AnonymousInitializerDecl:
			code = k.Body
		}
		if code != nil && code.Body != 0 {
			out = append(out, code.Body)
		}
	}
	return out
}

func (f *File) Body(id BodyId) *Body {
	b := &f.Bodies[id.Idx()]
	if b.Released {
		panic(fmt.Sprintf("hir: body %d of file %d was released after its file was done (a reader the release does not know)", id, f.Id))
	}
	return b
}
