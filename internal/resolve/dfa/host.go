// Package dfa is the control flow graph and data flow analysis (smart casts): a port of
// crates/kestrel_resolve/src/dfa (FirDataFlowAnalyzer.kt, LogicSystem.kt, Flow.kt, DfaVariables.kt,
// the CFG builder and renderer of compiler/fir/resolve/.../dfa and fir/semantics.api/.../dfa).
//
// The analyzer is driven by body resolution exactly where the FIR transformers call
// dataFlowAnalyzer.*. Expressions are ExprRefs allocated by body resolution (stable for one file
// resolution, as FIR object identity; a smart cast wrapper is a new ExprRef whose shape points
// to the original), declarations DeclKeys of the HIR. Facts needing resolution go through Host.
package dfa

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ExprRef is the identity of an expression (FIR object identity), allocated by body
// resolution: unique for the lifetime of one analysis and stable across smart-cast rewrapping.
type ExprRef uint32

// DeclKey is the identity of a declaration in the HIR of the current file (Body 0: the file
// arena).
type DeclKey struct {
	Body sema.BodyId
	Decl sema.DeclId
}

// DfaSymbolKind tags a DfaSymbol.
type DfaSymbolKind uint8

const (
	// SymCallable: variables (properties, locals, parameters, fields, enum entries), functions.
	SymCallable DfaSymbolKind = iota
	// SymClass: classes and objects (this@C, object accesses, static receivers).
	SymClass
	// SymExtensionReceiver: FirReceiverParameterSymbol of the extension receiver of a callable
	// or lambda (Callable).
	SymExtensionReceiver
)

// DfaSymbol is the FirBasedSymbol of a RealVariable.
type DfaSymbol struct {
	Kind     DfaSymbolKind
	Callable sema.CallableSymbol
	Class    sema.ClassSymbol
}

func CallableSym(c sema.CallableSymbol) DfaSymbol { return DfaSymbol{Kind: SymCallable, Callable: c} }
func ClassSym(c sema.ClassSymbol) DfaSymbol       { return DfaSymbol{Kind: SymClass, Class: c} }
func ExtensionReceiverSym(c sema.CallableSymbol) DfaSymbol {
	return DfaSymbol{Kind: SymExtensionReceiver, Callable: c}
}

func (s DfaSymbol) hash() uint64 {
	id := uint64(s.Callable)
	if s.Kind == SymClass {
		id = uint64(s.Class)
	}
	return mix(uint64(s.Kind)+1, id)
}

// LiteralConst is the value of a FirLiteralExpression as far as DFA is concerned.
type LiteralConst uint8

const (
	LiteralNull LiteralConst = iota
	LiteralTrue
	LiteralFalse
	LiteralOther
)

// Callee is the callee of a FirResolvable, after unwrapFakeOverridesIfNecessary.
type Callee struct {
	Symbol DfaSymbol
	// IsVariable: symbol is FirVariableSymbol && symbol !is FirSyntheticPropertySymbol.
	IsVariable bool
	// IsContextParameter: symbol.isContextParameter().
	IsContextParameter bool
	// IsSingleton: an enum entry or an object (processEqContractsForExhaustiveness).
	IsSingleton bool
}

// ShapeKind tags an ExprShape.
type ShapeKind uint8

const (
	ShapeOther ShapeKind = iota
	// ShapeSmartCast is FirSmartCastExpression (Original).
	ShapeSmartCast
	// ShapeSafeCall is FirSafeCallExpression (Receiver, Selector: none for non-expression
	// selectors (a?.x = b), SafeCallKind).
	ShapeSafeCall
	// ShapeCheckedSafeCallSubject (Original: the original receiver).
	ShapeCheckedSafeCallSubject
	// ShapeCheckNotNull is FirCheckNotNullCall (Original: the argument).
	ShapeCheckNotNull
	// ShapeDesugaredAssignmentValueReference (Original: the expression).
	ShapeDesugaredAssignmentValueReference
	// ShapeThisReceiver is FirThisReceiverExpression with its bound symbol (Bound).
	ShapeThisReceiver
	// ShapeResolvedQualifier: qualifierSymbol?.fullyExpandedClass() (Class) and
	// accessedObjectSymbol when it is a singleton (SingletonObject).
	ShapeResolvedQualifier
	// ShapeCallableReference is FirCallableReferenceAccess.
	ShapeCallableReference
	// ShapeResolvable is any other FirResolvable (Callee, DispatchReceiver, ExtensionReceiver,
	// IsPropertyAccess).
	ShapeResolvable
	// ShapeLiteral is FirLiteralExpression (Literal).
	ShapeLiteral
	// ShapeWhenSubject is FirWhenSubjectExpression (Subject, Callee: the subject variable).
	ShapeWhenSubject
	// ShapeAnonymousFunction is FirAnonymousFunctionExpression (Function).
	ShapeAnonymousFunction
)

// ExprShape are the structural facts DFA reads from an expression (unwrapElement,
// DataFlowVariable.of); the fields used depend on Kind, 0 / nil / false for none.
type ExprShape struct {
	Kind              ShapeKind
	Original          ExprRef
	Receiver          ExprRef
	Selector          ExprRef
	HasSelector       bool
	SafeCallKind      hir.SafeCallKind
	Bound             DfaSymbol
	HasBound          bool
	Class             sema.ClassSymbol
	SingletonObject   DfaSymbol
	HasSingleton      bool
	Callee            Callee
	HasCallee         bool
	DispatchReceiver  ExprRef
	HasDispatch       bool
	ExtensionReceiver ExprRef
	HasExtension      bool
	IsPropertyAccess  bool
	Literal           LiteralConst
	Subject           ExprRef
	HasSubject        bool
	Function          DeclKey
}

// VariableDeclKind tags a VariableDeclInfo.
type VariableDeclKind uint8

const (
	// DeclNotAVariable: symbol.fir !is FirVariable (classes, objects, functions).
	DeclNotAVariable VariableDeclKind = iota
	DeclEnumEntry
	DeclErrorProperty
	DeclValueParameter
	// DeclBackingField (IsVal).
	DeclBackingField
	// DeclField is FirField (Java fields, delegate fields; IsVal).
	DeclField
	// DeclProperty (Property).
	DeclProperty
)

// VariableDeclInfo is what RealVariable.propertyStability reads from symbol.fir.
type VariableDeclInfo struct {
	Kind     VariableDeclKind
	IsVal    bool
	Property PropertyInfo
}

// PropertyInfo are the facts of a FirProperty.
type PropertyInfo struct {
	IsExpect bool
	// IsDelegated: delegate != null.
	IsDelegated bool
	// IsDelegatedMember: FirProperty.isDelegated (origin == Delegated), a member implemented by
	// class delegation.
	IsDelegatedMember bool
	// IsLocal: symbol is FirLocalPropertySymbol.
	IsLocal             bool
	IsVar               bool
	IsLateinit          bool
	IsInstanceExtension bool
	// HasCustomGetter: getter !is FirDefaultPropertyAccessor?.
	HasCustomGetter       bool
	IsPrivate             bool
	IsFinal               bool
	IsEffectivelyLocal    bool
	IsImplicitWhenSubject bool
}

// InlineStatus is the InlineStatus of an anonymous function.
type InlineStatus uint8

const (
	Inline InlineStatus = iota
	CrossInline
	NoInline
	UnknownInline
)

// TypeParamSubstitution is an entry of CallContractInfo.Substitution.
type TypeParamSubstitution struct {
	Param sema.TypeParamId
	Type  sema.TypeId
}

// CallContractInfo are the facts the analyzer needs about a function call for
// processConditionalContract.
type CallContractInfo struct {
	// BooleanNotReceiver: callee.symbol.callableId == StandardClassIds.Callables.not, the
	// dispatch receiver of the call.
	BooleanNotReceiver    ExprRef
	HasBooleanNotReceiver bool
	// DirectEquals: callee.isEquals(session) && StrictEquals: the single argument and
	// equalityBoundTypeOfParameter.
	DirectEqualsArgument ExprRef
	DirectEqualsType     sema.TypeId
	HasDirectEquals      bool
	// Contract is resolvedContractDescription of the callee (nil: none).
	Contract *contract.ResolvedContract
	// OrderedArguments are orderedArguments(callee): receiver, value arguments in parameter
	// order, context arguments (and the rvalue of an assignment); HasOrderedArguments false
	// when the call has no argument mapping; an argument is 0 with its OrderedArgumentSet entry
	// false for none.
	OrderedArguments    []ExprRef
	OrderedArgumentSet  []bool
	HasOrderedArguments bool
	// Substitution is getSubstitutor(...) as a type parameter map.
	Substitution []TypeParamSubstitution
}

// Features are the language features read by the analyzer.
type Features struct {
	UnstableSmartcastOnDelegatedProperties                       bool
	AllowSmartCastsOnValueClassUnderlyingProperties              bool
	ProhibitNotNullSmartCastsBasedOnFlexibleComponentsInEquality bool
	ProhibitIllegalNotNullSmartCastsInEqualities                 bool
	StrictEquals                                                 bool
	DfaBooleanVariables                                          bool
	InferMoreImplicationsFromBooleanExpressions                  bool
}

// LambdaLastStatementKind is FirAnonymousFunction.lastStatement() as seen by
// returnExpressionsOfAnonymousFunction (blocks unwrapped).
type LambdaLastStatementKind uint8

const (
	// LastNone: no statements.
	LastNone LambdaLastStatementKind = iota
	// LastExplicitReturnToSelf: an explicit return@lambda that is the last statement.
	LastExplicitReturnToSelf
	// LastExpression: an expression (Expr).
	LastExpression
	// LastNonExpression: a non-expression statement (a Unit expression is built).
	LastNonExpression
)

// LambdaLastStatement is the last statement of a lambda.
type LambdaLastStatement struct {
	Kind LambdaLastStatementKind
	Expr ExprRef
}

// ImplicitValueInfo is an entry of Host.ImplicitValues: the bound symbol and original type.
type ImplicitValueInfo struct {
	Symbol DfaSymbol
	Type   sema.TypeId
}

// Host is the set of queries and callbacks of body resolution used by the data flow analyzer
// (every query corresponds to one upstream FIR access).
type Host interface {
	Ctx() ts.Context
	Features() Features
	// HirFile is the HIR of the file being resolved.
	HirFile() *hir.File

	Shape(e ExprRef) ExprShape
	// SourceNode is the syntax node of an expression (SrcNone when it has none).
	SourceNode(e ExprRef) sema.Src
	// ResolvedType is coneTypeOrNull (false while unresolved).
	ResolvedType(e ExprRef) (sema.TypeId, bool)

	// VariableDeclInfo is RealVariable.propertyStability's view of symbol.fir.
	VariableDeclInfo(s DfaSymbol) VariableDeclInfo
	// IsInCurrentOrFriendModule is symbol.fir.isInCurrentOrFriendModule(session).
	IsInCurrentOrFriendModule(s DfaSymbol) bool
	// IsValueClassUnderlyingProperty is isValueClassUnderlyingPropertyWithAllowedSmartcast
	// without the language feature check.
	IsValueClassUnderlyingProperty(s DfaSymbol) bool
	// SymbolType is returnTypeCalculator.tryCalculateReturnType(symbol) of a local property.
	SymbolType(s sema.CallableSymbol) sema.TypeId
	// LocalPropertySymbol is the symbol of a local property declared in the HIR (false before
	// it was resolved).
	LocalPropertySymbol(d DeclKey) (sema.CallableSymbol, bool)
	// LocalPropertyDecl is the HIR declaration of a local property symbol.
	LocalPropertyDecl(s sema.CallableSymbol) (DeclKey, bool)
	// SealedSiblings is getSealedSiblings() of a class or object.
	SealedSiblings(class sema.ClassId) []DfaSymbol
	// EnumSiblings is getEnumSiblings() of an enum entry.
	EnumSiblings(entry sema.CallableSymbol) []DfaSymbol
	// IsClassVisibleForSmartcast is visibilityChecker.isClassLikeVisible(...) for a regular
	// class; known false when the class is not a regular class.
	IsClassVisibleForSmartcast(class sema.ClassId) (visible, known bool)

	// CallContractInfo is the processConditionalContract input of a call (false when the
	// callee is not a function/property accessor).
	CallContractInfo(call ExprRef) (CallContractInfo, bool)
	// EqualsIsSafeForSmartCast is equalsOverrideContractCalculator.computeFor(type) ==
	// SAFE_FOR_SMART_CAST.
	EqualsIsSafeForSmartCast(leftType sema.TypeId) bool
	// EqualityBoundType is calculateEqualityBoundType.
	EqualityBoundType(leftType sema.TypeId) (sema.TypeId, bool)
	// ExplicitBackingFieldType is processBackingFieldAccess.
	ExplicitBackingFieldType(access ExprRef) (sema.TypeId, bool)
	// EqualityBoundTypeOfParameterAccess is processEqualsParameterAccess.
	EqualityBoundTypeOfParameterAccess(access ExprRef) (sema.TypeId, bool)
	// ReportSmartcastToTypeVariable is appendNonFatalDiagnostics(ConeSmartcastToTypeVariable).
	ReportSmartcastToTypeVariable(e ExprRef)

	// ThisDelegationTarget is the constructor of the same class a this(...)-delegating
	// constructor resolved to.
	ThisDelegationTarget(constructor DeclKey) (DeclKey, bool)

	// AnonymousFunctionLastStatement is FirAnonymousFunction.lastStatement().
	AnonymousFunctionLastStatement(f DeclKey) LambdaLastStatement
	// ReturnResult is FirReturnExpression.result.
	ReturnResult(ret ExprRef) (ExprRef, bool)
	// InvocationKind is anonymousFunction.invocationKind.
	InvocationKind(f DeclKey) (contract.EventOccurrencesRange, bool)
	InlineStatus(f DeclKey) InlineStatus
	// LambdaArgumentParent is function.lambdaArgumentParent: the call the lambda is an argument
	// of.
	LambdaArgumentParent(f DeclKey) (ExprRef, bool)

	// ImplicitValues appends receiverStack.implicitValues to buf.
	ImplicitValues(buf []ImplicitValueInfo) []ImplicitValueInfo
	// ImplicitUpdated is replaceImplicitValueType(symbol, smartCastedType).
	ImplicitUpdated(s DfaSymbol, t sema.TypeId)
}

// typeOf is resolvedType (panics upstream when unresolved; an error type here).
func typeOf(h Host, e ExprRef) sema.TypeId {
	if t, ok := h.ResolvedType(e); ok {
		return t
	}
	return h.Ctx().CreateErrorType("unresolved", 0)
}

// LoopKey is the HIR identity of a loop for the assignment analyzer.
type LoopKey struct {
	Body sema.BodyId
	Expr sema.ExprId
}

// mix combines hash words (FxHasher-style multiply).
func mix(h, x uint64) uint64 {
	const k = 0xf1357aea2e62a9c5
	return (h + x) * k
}
