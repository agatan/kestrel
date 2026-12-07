// Package calls ports call resolution, crates/kestrel_resolve/src/calls: tower resolution,
// candidates, resolution stages, argument mapping, overload conflict resolution
// (compiler/fir/resolve .../resolve/calls/** upstream), the call-completion part of
// .../fir/resolve/inference/** (FirCallCompleter, PostponedArgumentsAnalyzer,
// CompletionModeCalculator) and FirCallCompletionResultsWriterTransformer.
//
// # Boundary with body resolution
//
// FIR mutates one tree; here body resolution owns the resolved expressions, so expressions
// are opaque dfa.ExprRefs and the resolver queries them through Host. Results flow back as
// values: a CallResolutionResult and, after completion, writes of inferred types, resolved
// references and type arguments.
package calls

import (
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ExprRef is the identity of an expression of the body being resolved.
type ExprRef = dfa.ExprRef

// Session holds the session-wide components call resolution uses (FirSession + ScopeSession
// + InferenceComponents + typeApproximator); one per resolve session.
type Session struct {
	Resolver     *resolver.Resolver
	SessionId    sema.SessionId
	Scopes       *memberscope.ScopeSession
	Ctx          ts.Context
	Approximator *ts.Approximator
	Inference    *inference.Components
	// nullabilityMismatches is isTypeMismatchDueToNullability by (actual, expected) type.
	nullabilityMismatches sync.Map
	// equivalentCallables caches the override checks of areEquivalentTopLevelCallables by
	// (first, second) symbol: they compare the declarations only.
	equivalentCallables sync.Map
}

// NewSession creates the call resolution session of a scope session.
func NewSession(r *resolver.Resolver, ss *memberscope.ScopeSession) *Session {
	c := ts.NewContext(ss.Env)
	a := ts.NewApproximator(c)
	return &Session{Resolver: r, SessionId: ss.Env.SessionId(), Scopes: ss, Ctx: c, Approximator: a, Inference: inference.NewComponents(c, a)}
}

// Supports is LanguageFeature.X.isEnabled().
func (s *Session) Supports(f ts.LanguageFeature) bool { return s.Ctx.Supports(f) }

// ----------------------------------------------------------------------------- resolution mode

// ModeKind is the ResolutionMode subclass.
type ModeKind uint8

const (
	ModeContextDependent ModeKind = iota
	ModeDelegate
	ModeContextIndependent
	// ModeReceiverResolution (ForCallableReference: ReceiverResolution.ForCallableReference).
	ModeReceiverResolution
	ModeWithExpected
	ModeWithStatus
	// ModeUpdateImplicitTypeRef (Type).
	ModeUpdateImplicitTypeRef
	ModeAssignmentLValue
)

// ArrayLiteralPosition is ResolutionMode.ArrayLiteralPosition (0: none).
type ArrayLiteralPosition uint8

const (
	NoArrayLiteralPosition ArrayLiteralPosition = iota
	AnnotationArgumentPosition
	AnnotationParameterPosition
)

// Mode is ResolutionMode (a flat value; the fields used depend on Kind).
type Mode struct {
	Kind ModeKind
	// HintForContextSensitiveResolution: ContextDependent and WithExpected (0: none).
	HintForContextSensitiveResolution sema.TypeId
	// ForCallableReference: ReceiverResolution.
	ForCallableReference bool
	// Type: WithExpected (expectedType) and UpdateImplicitTypeRef.
	Type sema.TypeId
	// The WithExpectedType fields.
	ExpectedTypeSource   sema.Source
	LastStatementInBlock bool
	FromCast             bool
	ArrayLiteralPosition ArrayLiteralPosition
	ForceFullCompletion_ bool
}

var (
	ContextDependent   = Mode{Kind: ModeContextDependent}
	ReceiverResolution = Mode{Kind: ModeReceiverResolution}
	ContextIndependent = Mode{Kind: ModeContextIndependent}
)

// WithExpectedType is WithExpectedType(expectedTypeRef) with defaults.
func WithExpectedType(t sema.TypeId) Mode {
	return Mode{Kind: ModeWithExpected, Type: t, ExpectedTypeSource: sema.SourceNone, ForceFullCompletion_: true}
}

// ForceFullCompletion is forceFullCompletion.
func (m *Mode) ForceFullCompletion() bool {
	switch m.Kind {
	case ModeContextIndependent, ModeReceiverResolution, ModeAssignmentLValue:
		return true
	case ModeWithExpected:
		return m.ForceFullCompletion_
	}
	return false
}

// ExpectedType is ResolutionMode.expectedType (0 for casts and other modes).
func (m *Mode) ExpectedType() sema.TypeId {
	if m.Kind == ModeWithExpected && !m.FromCast {
		return m.Type
	}
	return 0
}

// Hint is hintForContextSensitiveResolution.
func (m *Mode) Hint() sema.TypeId {
	if m.Kind == ModeContextDependent || m.Kind == ModeWithExpected {
		return m.HintForContextSensitiveResolution
	}
	return 0
}

func (m *Mode) IsContextDependent() bool { return m.Kind == ModeContextDependent }

// ----------------------------------------------------------------------------- expressions

// AnonymousFunction is what an anonymous function expression looks like before its body is
// analyzed (the parts of FirAnonymousFunction that preprocessLambdaArgument and the lambda
// atoms read); declared types are already resolved.
type AnonymousFunction struct {
	// Expr is the anonymous function declaration (identity for constraint positions).
	Expr                     ExprRef
	Source                   sema.Source
	IsLambda                 bool
	HasExplicitParameterList bool
	IsTrailingLambda         bool
	// ValueParameterTypes are the declared types (0: implicit), in order.
	ValueParameterTypes []sema.TypeId
	ValueParameterNames []sema.Name
	// ReceiverType of a function expression fun T.() {} (0: none).
	ReceiverType          sema.TypeId
	ContextParameterTypes []sema.TypeId
	// ReturnType of a function expression (0: implicit / lambda).
	ReturnType sema.TypeId
	IsSuspend  bool
	// Label of the lambda (0: none).
	Label sema.Name
}

// CallableReference is what the resolver reads from a FirCallableReferenceAccess.
type CallableReference struct {
	Expr                 ExprRef
	Name                 sema.Name
	CalleeSource         sema.Source
	ExplicitReceiver     ExprRef
	HasExplicitReceiver  bool
	HasQuestionMarkAtLHS bool
	// HasResolvedType: the reference already has a resolved type.
	HasResolvedType bool
}

// ResolvedQualifier is FirResolvedQualifier (built here and materialized by body resolution).
type ResolvedQualifier struct {
	Source            sema.Source
	Package           sema.FqName
	RelativeClassName sema.FqName // 0: none
	// Symbol is the class or type alias (0: package).
	Symbol sema.ClassSymbol
	// ExpandedClass: the expanded class of a type alias, otherwise Symbol.
	ExpandedClass sema.ClassSymbol
	// TypeArguments are the explicit ones (a placeholder `_` is an invariant error type).
	TypeArguments []sema.Projection
	// ResolvedType: the object type, the companion type, Unit for packages and classes
	// without companion.
	ResolvedType sema.TypeId
	// AccessedObjectSymbol: object or companion that the qualifier can be used as a value of.
	AccessedObjectSymbol      sema.ClassSymbol
	ResolvedToCompanionObject bool
	ExplicitParent            ExprRef
	HasExplicitParent         bool
	IsFullyQualified          bool
	CanBeValue                bool
	// VisibilityError: FirErrorResolvedQualifier with ConeVisibilityError (the class is
	// invisible).
	VisibilityError bool
	// NestedClassAccessedViaInstanceReference: a nested classifier selected on a qualifier with
	// type arguments, with the source of its name (Src none: not the case).
	NestedClassAccessedViaInstanceReference    sema.Source
	HasNestedClassAccessedViaInstanceReference bool
	// TypeArgumentsForOuterClass: ConeTypeArgumentsForOuterClass among the non-fatal
	// diagnostics.
	TypeArgumentsForOuterClass bool
}

// ExprKindTag is the kind of an expression as far as call resolution is concerned.
type ExprKindTag uint8

const (
	ExprOther ExprKindTag = iota
	ExprAnonymousFunction
	ExprCallableReference
	ExprResolvedQualifier
	// ExprSafeCall (Selector: selector?.unwrapSmartcastExpression()).
	ExprSafeCall
	// ExprBlock (Selector: lastExpression).
	ExprBlock
	// ExprErrorExpression (Selector: expression).
	ExprErrorExpression
	// ExprQualifiedErrorAccess (Selector).
	ExprQualifiedErrorAccess
	ExprCollectionLiteral
	ExprSmartCast
	// ExprCheckNotNull (Original: the argument; Candidate).
	ExprCheckNotNull
	// ExprCheckedSafeCallSubject (Original: the original receiver).
	ExprCheckedSafeCallSubject
	// ExprThisReceiver (ImplicitValue, IsImplicit, Bound).
	ExprThisReceiver
	ExprSuperReceiver
	// ExprLiteral (RenderedValue, IsNull).
	ExprLiteral
	ExprIntegerLiteralOperatorCall
)

// ExprKind is what the resolver knows about an expression (the `is` checks it performs on
// FirExpressions; the fields used depend on Tag).
type ExprKind struct {
	Tag               ExprKindTag
	AnonymousFunction *AnonymousFunction
	CallableReference *CallableReference
	Qualifier         *ResolvedQualifier
	Selector          ExprRef
	HasSelector       bool
	Original          ExprRef
	// The FirSmartCastExpression fields.
	IsStable                            bool
	SmartcastType                       sema.TypeId
	SmartcastTypeWithoutNullableNothing sema.TypeId
	Stability                           hir.SmartcastStability
	// CalleeName of the original of a smart cast (the CALLEE_NAME of SMARTCAST_IMPOSSIBLE;
	// "": none).
	CalleeName string
	// Candidate is the not yet completed candidate of a FirResolvable or `!!` (nil: none).
	Candidate     *Candidate
	ImplicitValue *towerdata.ImplicitValue
	IsImplicit    bool
	Bound         *hir.ThisOwner
	RenderedValue string
	IsNull        bool
}

// ----------------------------------------------------------------------------- host

// ContainingDeclaration is a containingDeclarations element (Class or Callable).
type ContainingDeclaration struct {
	Class    sema.ClassSymbol
	Callable sema.CallableSymbol
}

// Host is the part of BodyResolveComponents / BodyResolveContext / the expressions transformer
// that call resolution reads or calls back into; implemented by body resolution.
type Host interface {
	Session() *Session
	// Arena allocates the host's calls and constraint systems (nil: the heap).
	Arena() *Arena
	// File is components.file.
	File() sema.FileId
	// ContainingDeclarations are containingDeclarations (innermost last).
	ContainingDeclarations() []ContainingDeclaration
	// TowerDataContext is BodyResolveContext.towerDataContext.
	TowerDataContext() *towerdata.Context
	// FileImportsScope are the importing scopes of the file, innermost first.
	FileImportsScope() []*resolver.Scope

	ExprKind(e ExprRef) ExprKind
	// ResolvedType is resolvedType (arguments are resolved before atoms are made).
	ResolvedType(e ExprRef) sema.TypeId
	ExprSource(e ExprRef) sema.Source
	// CalleeSourceOfCallWith is sourceOfCallToSymbolWith(typeVariable) (false: none).
	CalleeSourceOfCallWith(callSite ExprRef, p sema.TypeParamId) (sema.Source, bool)
	// AnonymousFunctionValueParameters are the declared types (0: implicit) and sources of the
	// value parameters of an anonymous function expression (false: another expression).
	AnonymousFunctionValueParameters(e ExprRef) ([]ParameterTypeAndSource, bool)
	// IsTrailingLambdaOnNewLine is KtLambdaExpression.isTrailingLambdaOnNewLine.
	IsTrailingLambdaOnNewLine(e ExprRef) bool
	// IsImplicitUnitOfBareReturn: the result of a `return` without value.
	IsImplicitUnitOfBareReturn(e ExprRef) bool
	// IsImplicitUnitForEmptyLambda is FirExpression.isImplicitUnitForEmptyLambda.
	IsImplicitUnitForEmptyLambda(e ExprRef) bool

	// ReturnType is returnTypeCalculator.tryCalculateReturnType(symbol).
	ReturnType(s sema.CallableSymbol) sema.TypeId
	// PrepareReturnType computes the implicit return type of s now if that needs the host's
	// state (members of the local classes being resolved); called for every candidate symbol.
	PrepareReturnType(s sema.CallableSymbol)
	// WithCallableReferenceTowerDataContext runs f in the tower data context saved when the
	// callable reference e was postponed.
	WithCallableReferenceTowerDataContext(e ExprRef, f func(Host))
	// ResolvedVariableOf is receiverExpression.toResolvedCallableSymbol() (0: none).
	ResolvedVariableOf(e ExprRef) sema.CallableSymbol
	// DataFlowVariable is dataFlowAnalyzer.getOrCreateVariable(receiverExpression) (nil: none;
	// an opaque comparable value).
	DataFlowVariable(e ExprRef) any

	// BuildResolvedQualifier materializes a FirResolvedQualifier as an expression.
	BuildResolvedQualifier(q ResolvedQualifier) ExprRef
	// MarkQualifierNotUsedAsExpression is FirResolvedQualifier.markNotUsedAsExpression().
	MarkQualifierNotUsedAsExpression(q ExprRef)
	// MarkQualifierNotFunctionAsOperator: an object used as an operator through its invoke.
	MarkQualifierNotFunctionAsOperator(q ExprRef, s sema.ClassSymbol)
	// MarkQualifierResolvedToCompanionRecentlyFixed is
	// appendNonFatalDiagnostics(ConeResolvedToCompanionObjectWasRecentlyFixed).
	MarkQualifierResolvedToCompanionRecentlyFixed(q ExprRef)
	// ImplicitReceiverExpression is ImplicitValue.computeExpression().
	ImplicitReceiverExpression(v *towerdata.ImplicitValue) ExprRef
	// BuildInvokeReceiver is createExplicitReceiverForInvokeByCallable (false: none).
	BuildInvokeReceiver(r InvokeReceiverRequest) (ExprRef, bool)
	// AnalyzeLambda is LambdaAnalyzer.analyzeAndGetLambdaReturnArguments.
	AnalyzeLambda(r LambdaAnalysisRequest) LambdaAnalysisResult
	// CallableReferenceAnalyzed is PostponedArgumentsAnalyzer.processCallableReference.
	CallableReferenceAnalyzed(reference ExprRef, resolvedType sema.TypeId)
	// MatchingParameterFunctionType is FirAnonymousFunction.matchingParameterFunctionType
	// (0: before its analysis).
	MatchingParameterFunctionType(function sema.CallableSymbol) sema.TypeId
	// InferenceSession is BodyResolveContext.inferenceSession (nil: DEFAULT).
	InferenceSession() *InferenceSession
}

// ParameterTypeAndSource is a declared value parameter type (0: implicit) and its source.
type ParameterTypeAndSource struct {
	Type   sema.TypeId
	Source sema.Source
}
