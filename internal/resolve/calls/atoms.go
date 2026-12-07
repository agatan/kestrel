package calls

// Port of ConeResolutionAtoms.kt via crates/kestrel_resolve/src/calls/atoms.rs. Atoms are shared
// pointers; some of their state is assigned after creation (subAtom, analyzed, revised expected
// types). Postponed atoms are handed to the completer as inference.PostponedAtom values of a
// kind-specific wrapper type (Marker): wrappers of the same atom compare equal, preserving atom
// identity as upstream.

import (
	"math"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
)

// AtomExprKind is the kind of the expression of an atom.
type AtomExprKind uint8

const (
	// AtomExprBody: an expression of the body.
	AtomExprBody AtomExprKind = iota
	// AtomExprImplicit: the implicit `this` of an implicit receiver or the access of a context
	// parameter, with the value's type when the atom was created.
	AtomExprImplicit
	// AtomExprStub is FirExpressionStub (callable reference LHS types, stub context arguments).
	AtomExprStub
)

// AtomExpr is ConeResolutionAtom.expression.
type AtomExpr struct {
	Kind  AtomExprKind
	Expr  ExprRef
	Value *towerdata.ImplicitValue
	// Type of an implicit value or stub (0: a stub without type).
	Type   sema.TypeId
	Source sema.Source
}

// BodyExpr is the expression of a body atom (false: another kind).
func (e *AtomExpr) BodyExpr() (ExprRef, bool) { return e.Expr, e.Kind == AtomExprBody }

// ArgumentWrapper is the FirNamedArgumentExpression / FirSpreadArgumentExpression around an
// argument.
type ArgumentWrapper struct {
	Name     sema.Name
	IsSpread bool
	Source   sema.Source
}

// AtomKind is the ConeResolutionAtom subclass.
type AtomKind uint8

const (
	// AtomSimpleLeaf is ConeSimpleLeafResolutionAtom.
	AtomSimpleLeaf AtomKind = iota
	// AtomWithSingleChild is ConeResolutionAtomWithSingleChild (SubAtom).
	AtomWithSingleChild
	// AtomWithCandidate is ConeAtomWithCandidate (Candidate).
	AtomWithCandidate
	// AtomWithPostponedChild is ConeResolutionAtomWithPostponedChild (SubAtom once set,
	// FallbackSubAtom).
	AtomWithPostponedChild
	// AtomPostponed: the ConePostponedResolvedAtom subclasses (Postponed).
	AtomPostponed
)

// Atom is ConeResolutionAtom.
type Atom struct {
	Expr AtomExpr
	// Wrapper is the named/spread wrapper of an argument atom (nil: none).
	Wrapper         *ArgumentWrapper
	Kind            AtomKind
	SubAtom         *Atom
	subAtomSet      bool
	FallbackSubAtom *Atom
	Candidate       *Candidate
	Postponed       *PostponedAtom
}

func leafAtom(e AtomExpr) *Atom { return &Atom{Expr: e} }

func postponedAtom(e AtomExpr, p *PostponedAtom) *Atom {
	return &Atom{Expr: e, Kind: AtomPostponed, Postponed: p}
}

func bodyExpr(e ExprRef) AtomExpr { return AtomExpr{Kind: AtomExprBody, Expr: e} }

// SetPostponedSubAtom is ConeResolutionAtomWithPostponedChild.subAtom = atom.
func (a *Atom) SetPostponedSubAtom(sub *Atom) {
	if a.Kind != AtomWithPostponedChild {
		panic("calls: setPostponedSubAtom on a non-postponed-child atom")
	}
	if a.subAtomSet {
		panic("calls: subAtom already initialized")
	}
	a.SubAtom, a.subAtomSet = sub, true
}

// UseFallbackSubAtom is useFallbackSubAtom().
func (a *Atom) UseFallbackSubAtom() {
	if a.Kind != AtomWithPostponedChild {
		panic("calls: useFallbackSubAtom on a non-postponed-child atom")
	}
	if a.subAtomSet {
		panic("calls: subAtom already initialized")
	}
	a.SubAtom, a.subAtomSet = a.FallbackSubAtom, true
}

// MakeFreshCopy is makeFreshCopy() of a postponed-child atom (other atoms are returned as is).
func (a *Atom) MakeFreshCopy() *Atom {
	switch a.Kind {
	case AtomWithPostponedChild:
		return &Atom{Expr: a.Expr, Wrapper: a.Wrapper, Kind: AtomWithPostponedChild, FallbackSubAtom: a.FallbackSubAtom}
	case AtomWithSingleChild:
		n := &Atom{Expr: a.Expr, Wrapper: a.Wrapper, Kind: AtomWithSingleChild}
		if a.SubAtom != nil {
			n.SubAtom = a.SubAtom.MakeFreshCopy()
		}
		return n
	}
	return a
}

// ResolvedType is expression.resolvedType.
func (a *Atom) ResolvedType(h Host) sema.TypeId {
	switch a.Expr.Kind {
	case AtomExprBody:
		return h.ResolvedType(a.Expr.Expr)
	case AtomExprImplicit:
		return a.Expr.Type
	}
	if a.Expr.Type != 0 {
		return a.Expr.Type
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "stub"})
}

// Source is expression.source.
func (a *Atom) Source(h Host) sema.Source {
	if a.Wrapper != nil {
		return a.Wrapper.Source
	}
	switch a.Expr.Kind {
	case AtomExprBody:
		return h.ExprSource(a.Expr.Expr)
	case AtomExprImplicit:
		return a.Expr.Value.Source
	}
	return a.Expr.Source
}

// ElementRef is the element of the atom's expression for constraint positions.
func (a *Atom) ElementRef() inference.ElementRef {
	if a.Expr.Kind == AtomExprBody {
		return elementOf(a.Expr.Expr)
	}
	return noElement
}

const noElement = inference.ElementRef(math.MaxUint32)

// elementOf is the ElementRef of an expression (constraint positions refer to expressions by
// identity).
func elementOf(e ExprRef) inference.ElementRef { return inference.ElementRef(e) }

// exprOfElement is the expression of an ElementRef built by elementOf (false: none).
func exprOfElement(e inference.ElementRef) (ExprRef, bool) { return ExprRef(e), e != noElement }

// createRawAtom is ConeResolutionAtom.createRawAtom(argument) for a call argument (the wrapper
// becomes a ConeResolutionAtomWithSingleChild).
func createRawAtom(h Host, a *CallArgument) *Atom {
	inner := createRawAtomForExpr(h, a.Expr)
	if a.Kind == hir.ArgPositional || a.Kind == hir.ArgTrailingLambda {
		return inner
	}
	return &Atom{Expr: bodyExpr(a.Expr), Wrapper: &ArgumentWrapper{Name: a.Name(), IsSpread: a.IsSpread(), Source: a.Source}, Kind: AtomWithSingleChild,
		SubAtom: inner}
}

// isTrailingLambdaAtom: the atom of a trailing lambda (FirAnonymousFunctionExpression.isTrailingLambda).
func isTrailingLambdaAtom(h Host, a *Atom) bool {
	if a.Wrapper != nil || a.Expr.Kind != AtomExprBody {
		return false
	}
	k := h.ExprKind(a.Expr.Expr)
	return k.Tag == ExprAnonymousFunction && k.AnonymousFunction.IsTrailingLambda
}

// createRawAtomForExpr is createRawAtom(expression).
func createRawAtomForExpr(h Host, e ExprRef) *Atom {
	single := func(sub ExprRef, has bool) *Atom {
		a := &Atom{Expr: bodyExpr(e), Kind: AtomWithSingleChild}
		if has {
			a.SubAtom = createRawAtomForExpr(h, sub)
		}
		return a
	}
	postponedChild := func() *Atom { return &Atom{Expr: bodyExpr(e), Kind: AtomWithPostponedChild} }
	k := h.ExprKind(e)
	switch k.Tag {
	case ExprAnonymousFunction:
		return postponedChild()
	case ExprCallableReference:
		if k.CallableReference.HasResolvedType {
			return leafAtom(bodyExpr(e))
		}
		return postponedChild()
	case ExprCollectionLiteral:
		// Context-sensitive resolution of property accesses / qualifiers
		// (shouldBeResolvedInContextSensitiveMode) is not supported yet: plain atoms.
		return postponedChild()
	case ExprSafeCall, ExprErrorExpression, ExprBlock:
		return single(k.Selector, k.HasSelector)
	case ExprQualifiedErrorAccess:
		return single(k.Selector, true)
	case ExprOther, ExprCheckNotNull:
		if k.Candidate != nil {
			return &Atom{Expr: bodyExpr(e), Kind: AtomWithCandidate, Candidate: k.Candidate}
		}
	}
	return leafAtom(bodyExpr(e))
}

// unwrapPostponed: the postponed atom reachable through sub atoms (not through nested
// candidates; nil: none).
func unwrapPostponed(a *Atom) *PostponedAtom {
	for a != nil {
		switch a.Kind {
		case AtomPostponed:
			return a.Postponed
		case AtomWithPostponedChild, AtomWithSingleChild:
			a = a.SubAtom
		default:
			return nil
		}
	}
	return nil
}

// ----------------------------------------------------------------------------- postponed atoms

// PostponedKind is the ConePostponedResolvedAtom subclass.
type PostponedKind uint8

const (
	PostponedResolvedLambda PostponedKind = iota
	PostponedLambdaWithTypeVariableAsExpectedType
	PostponedResolvedCallableReference
)

// CallableReferenceState is ConeResolvedCallableReferenceAtom.State.
type CallableReferenceState uint8

const (
	NotResolvedYet CallableReferenceState = iota
	PostponedBecauseOfAmbiguity
	ResolvedReference
)

func (s CallableReferenceState) NeedsResolution() bool { return s != ResolvedReference }

// PostponedAtom is ConePostponedResolvedAtom (the fields used depend on Kind).
type PostponedAtom struct {
	Kind     PostponedKind
	Expr     ExprRef
	Analyzed bool
	// ContainingCallCandidate is containingCallCandidate (nil: none).
	ContainingCallCandidate *Candidate
	registeredTypeVariables []sema.TypeVarId
	// AnonymousFunctionIfReturnExpression (0 with hasAnonymousFunction false: none).
	AnonymousFunctionIfReturnExpression    ExprRef
	HasAnonymousFunctionIfReturnExpression bool
	session                                *Session

	// ConeResolvedLambdaAtom and ConeLambdaWithTypeVariableAsExpectedTypeAtom.
	AnonymousFunction *AnonymousFunction

	// ConeResolvedLambdaAtom.
	expectedType                            sema.TypeId // 0: none
	ExpectedFunctionTypeKind                sema.FunctionTypeKind
	HasExpectedFunctionTypeKind             bool
	ReceiverType                            sema.TypeId // 0: none
	ContextParameterTypes                   []sema.TypeId
	ParameterTypes                          []sema.TypeId
	returnType                              sema.TypeId
	typeVariableForLambdaReturnType         sema.TypeVarId // 0: none
	CoerceFirstParameterToExtensionReceiver bool
	SourceForFunctionExpression             sema.Source
	HasSourceForFunctionExpression          bool
	// ReturnStatements are set after analysis.
	ReturnStatements []*Atom
	// AnalyzedReturnTypeRef is the lambda's returnTypeRef once its body is analyzed with an
	// expected return type from the call position (0 while it stays implicit).
	AnalyzedReturnTypeRef sema.TypeId

	// ConeLambdaWithTypeVariableAsExpectedTypeAtom and ConeResolvedCallableReferenceAtom.
	initialExpectedType sema.TypeId
	revisedExpectedType sema.TypeId
	// ConeLambdaWithTypeVariableAsExpectedTypeAtom.
	parameterTypesFromDeclaration    []sema.TypeId
	hasParameterTypesFromDeclaration bool
	// SubAtom of a lambda with a type variable as expected type (nil: none).
	SubAtom *PostponedAtom

	// ConeResolvedCallableReferenceAtom.
	LhsAsType *CallableReferenceLhsAsType
	State     CallableReferenceState
	// ResultingReference is the resolution result of the reference (nil: none).
	ResultingReference *NamedReference
	// ResultingTypeForCallableReference (0: none).
	ResultingTypeForCallableReference sema.TypeId
}

// NewResolvedLambda is ConeResolvedLambdaAtom(...).
func NewResolvedLambda(s *Session, f *AnonymousFunction, expectedType sema.TypeId, kind sema.FunctionTypeKind, hasKind bool, receiverType sema.TypeId,
	contextParameterTypes, parameterTypes []sema.TypeId, returnType sema.TypeId, typeVariableForLambdaReturnType sema.TypeVarId,
	coerceFirstParameterToExtensionReceiver bool, containing *Candidate, sourceForFunctionExpression sema.Source, hasSource bool) *PostponedAtom {
	return &PostponedAtom{Kind: PostponedResolvedLambda, Expr: f.Expr, ContainingCallCandidate: containing, session: s, AnonymousFunction: f,
		expectedType: expectedType, ExpectedFunctionTypeKind: kind, HasExpectedFunctionTypeKind: hasKind, ReceiverType: receiverType,
		ContextParameterTypes: contextParameterTypes, ParameterTypes: parameterTypes, returnType: returnType,
		typeVariableForLambdaReturnType: typeVariableForLambdaReturnType, CoerceFirstParameterToExtensionReceiver: coerceFirstParameterToExtensionReceiver,
		SourceForFunctionExpression: sourceForFunctionExpression, HasSourceForFunctionExpression: hasSource}
}

// NewLambdaWithTypeVariableAsExpectedType is ConeLambdaWithTypeVariableAsExpectedTypeAtom(...).
func NewLambdaWithTypeVariableAsExpectedType(s *Session, f *AnonymousFunction, initialExpectedType sema.TypeId, containing *Candidate,
	anonymousFunctionIfReturnExpression ExprRef, hasReturnExpression bool) *PostponedAtom {
	return &PostponedAtom{Kind: PostponedLambdaWithTypeVariableAsExpectedType, Expr: f.Expr, ContainingCallCandidate: containing, session: s,
		AnonymousFunction: f, initialExpectedType: initialExpectedType, AnonymousFunctionIfReturnExpression: anonymousFunctionIfReturnExpression,
		HasAnonymousFunctionIfReturnExpression: hasReturnExpression}
}

// NewResolvedCallableReference is ConeResolvedCallableReferenceAtom(...).
func NewResolvedCallableReference(s *Session, e ExprRef, initialExpectedType sema.TypeId, lhsAsType *CallableReferenceLhsAsType, containing *Candidate,
	anonymousFunctionIfReturnExpression ExprRef, hasReturnExpression bool) *PostponedAtom {
	return &PostponedAtom{Kind: PostponedResolvedCallableReference, Expr: e, ContainingCallCandidate: containing, session: s,
		initialExpectedType: initialExpectedType, LhsAsType: lhsAsType, AnonymousFunctionIfReturnExpression: anonymousFunctionIfReturnExpression,
		HasAnonymousFunctionIfReturnExpression: hasReturnExpression}
}

// ExpectedTypeOf is the expectedType of the atom (0: none).
func (p *PostponedAtom) ExpectedTypeOf() sema.TypeId {
	switch p.Kind {
	case PostponedResolvedLambda:
		return p.expectedType
	case PostponedLambdaWithTypeVariableAsExpectedType:
		if p.revisedExpectedType != 0 {
			return p.revisedExpectedType
		}
		return p.initialExpectedType
	}
	if p.State != PostponedBecauseOfAmbiguity || p.revisedExpectedType == 0 {
		return p.initialExpectedType
	}
	return p.revisedExpectedType
}

// InitialExpectedType of a lambda with a type variable as expected type or a callable reference.
func (p *PostponedAtom) InitialExpectedType() sema.TypeId { return p.initialExpectedType }

func (p *PostponedAtom) ReturnType() sema.TypeId { return p.returnType }

func (p *PostponedAtom) SetReturnType(t sema.TypeId) { p.returnType = t }

// TypeVariableForLambdaReturnType (0: none).
func (p *PostponedAtom) TypeVariableForLambdaReturnType() sema.TypeVarId {
	return p.typeVariableForLambdaReturnType
}

// ReplaceExpectedType is replaceExpectedType(expectedType, newReturnType).
func (p *PostponedAtom) ReplaceExpectedType(expectedType, newReturnType sema.TypeId) {
	p.expectedType, p.returnType = expectedType, newReturnType
}

// ReplaceTypeVariableForLambdaReturnType is replaceTypeVariableForLambdaReturnType(...).
func (p *PostponedAtom) ReplaceTypeVariableForLambdaReturnType(v sema.TypeVarId) {
	p.typeVariableForLambdaReturnType = v
}

// lambdaInputTypes is ConeResolvedLambdaAtom.inputTypes.
func (p *PostponedAtom) lambdaInputTypes() []sema.TypeId {
	v := make([]sema.TypeId, 0, len(p.ParameterTypes)+1+len(p.ContextParameterTypes))
	v = append(v, p.ParameterTypes...)
	if p.ReceiverType != 0 {
		v = append(v, p.ReceiverType)
	}
	return append(v, p.ContextParameterTypes...)
}

// IsPostponedBecauseOfAmbiguity is isPostponedBecauseOfAmbiguity.
func (p *PostponedAtom) IsPostponedBecauseOfAmbiguity() bool {
	return p.State == PostponedBecauseOfAmbiguity
}

// extractInputOutputTypesFromCallableReferenceExpectedType (false: none).
func extractInputOutputTypesFromCallableReferenceExpectedType(s *Session, expected sema.TypeId) ([]sema.TypeId, sema.TypeId, bool) {
	if expected == 0 {
		return nil, 0, false
	}
	t := expected.LowerBoundIfFlexible()
	if t.Kind() != sema.KClass || !s.Ctx.IsSomeFunctionType(t) {
		return nil, 0, false
	}
	return valueParameterTypesIncludingReceiver(s.Ctx, t), functionReturnType(s.Ctx, t), true
}

func (p *PostponedAtom) inputTypes() []sema.TypeId {
	switch p.Kind {
	case PostponedResolvedLambda:
		return p.lambdaInputTypes()
	case PostponedLambdaWithTypeVariableAsExpectedType:
		return []sema.TypeId{p.initialExpectedType}
	}
	if p.State == NotResolvedYet {
		return nil
	}
	expected := p.ExpectedTypeOf()
	if in, _, ok := extractInputOutputTypesFromCallableReferenceExpectedType(p.session, expected); ok {
		return in
	}
	if expected == 0 {
		return nil
	}
	return []sema.TypeId{expected}
}

func (p *PostponedAtom) outputType() sema.TypeId {
	switch p.Kind {
	case PostponedResolvedLambda:
		return p.returnType
	case PostponedLambdaWithTypeVariableAsExpectedType:
		return 0
	}
	if p.State == NotResolvedYet {
		return 0
	}
	_, o, _ := extractInputOutputTypesFromCallableReferenceExpectedType(p.session, p.ExpectedTypeOf())
	return o
}

func (p *PostponedAtom) revisedExpected() sema.TypeId {
	switch p.Kind {
	case PostponedLambdaWithTypeVariableAsExpectedType:
		return p.revisedExpectedType
	case PostponedResolvedCallableReference:
		if p.IsPostponedBecauseOfAmbiguity() {
			return p.revisedExpectedType
		}
		return p.ExpectedTypeOf()
	}
	return 0
}

func (p *PostponedAtom) createArgumentConstraintPosition() inference.ConstraintPosition {
	if p.HasAnonymousFunctionIfReturnExpression {
		return inference.ConstraintPosition{Kind: inference.PosLambdaArgument, Element: elementOf(p.AnonymousFunctionIfReturnExpression),
			ReturnExpression: elementOf(p.Expr), HasReturnExpression: true}
	}
	return inference.ArgumentPosition(elementOf(p.Expr))
}

// Marker is the atom as the completer sees it (the wrapper of its kind).
func (p *PostponedAtom) Marker() inference.PostponedAtom {
	switch p.Kind {
	case PostponedResolvedLambda:
		return lambdaMarker{p}
	case PostponedLambdaWithTypeVariableAsExpectedType:
		return tvLambdaMarker{revisableMarker{p}}
	}
	return revisableMarker{p}
}

// atomOfMarker is the postponed atom behind a marker.
func atomOfMarker(m inference.PostponedAtom) *PostponedAtom {
	switch x := m.(type) {
	case lambdaMarker:
		return x.p
	case tvLambdaMarker:
		return x.p
	case revisableMarker:
		return x.p
	}
	panic("calls: foreign postponed atom")
}

// lambdaMarker is ConeResolvedLambdaAtom as a FunctionLikeAtomMarker.
type lambdaMarker struct{ p *PostponedAtom }

func (m lambdaMarker) ExpectedType() sema.TypeId { return m.p.ExpectedTypeOf() }
func (m lambdaMarker) Analyzed() bool            { return m.p.Analyzed }
func (m lambdaMarker) Kind() inference.AtomKind  { return inference.AtomResolvedLambda }
func (m lambdaMarker) InputTypes() []sema.TypeId { return m.p.inputTypes() }
func (m lambdaMarker) OutputType() sema.TypeId   { return m.p.outputType() }

// revisableMarker is a PostponedAtomWithRevisableExpectedType (callable references; the base of
// lambdas with a type variable as expected type).
type revisableMarker struct{ p *PostponedAtom }

func (m revisableMarker) ExpectedType() sema.TypeId { return m.p.ExpectedTypeOf() }
func (m revisableMarker) Analyzed() bool            { return m.p.Analyzed }
func (m revisableMarker) Kind() inference.AtomKind {
	if m.p.Kind == PostponedLambdaWithTypeVariableAsExpectedType {
		return inference.AtomLambdaWithTypeVariableAsExpectedType
	}
	return inference.AtomResolvedCallableReference
}
func (m revisableMarker) InputTypes() []sema.TypeId        { return m.p.inputTypes() }
func (m revisableMarker) OutputType() sema.TypeId          { return m.p.outputType() }
func (m revisableMarker) RevisedExpectedType() sema.TypeId { return m.p.revisedExpected() }
func (m revisableMarker) ReviseExpectedType(t sema.TypeId) { m.p.revisedExpectedType = t }
func (m revisableMarker) RegisteredTypeVariables() []sema.TypeVarId {
	return m.p.registeredTypeVariables
}
func (m revisableMarker) AddRegisteredTypeVariables(vs []sema.TypeVarId) {
	m.p.registeredTypeVariables = append(m.p.registeredTypeVariables, vs...)
}
func (m revisableMarker) NeedsResolution() bool {
	return m.p.Kind == PostponedResolvedCallableReference && m.p.State.NeedsResolution()
}
func (m revisableMarker) CreateArgumentConstraintPosition() inference.ConstraintPosition {
	return m.p.createArgumentConstraintPosition()
}
func (m revisableMarker) IsFunctionExpression() bool {
	f := m.p.AnonymousFunction
	return f != nil && !f.IsLambda
}
func (m revisableMarker) IsFunctionExpressionWithReceiver() bool {
	f := m.p.AnonymousFunction
	return f != nil && !f.IsLambda && f.ReceiverType != 0
}
func (m revisableMarker) ContextParameterCountOfFunctionExpression() int {
	if f := m.p.AnonymousFunction; f != nil && !f.IsLambda {
		return len(f.ContextParameterTypes)
	}
	return 0
}
func (m revisableMarker) IsLambda() bool {
	f := m.p.AnonymousFunction
	return f != nil && f.IsLambda
}
func (m revisableMarker) IsSuspend() bool {
	f := m.p.AnonymousFunction
	return f != nil && f.IsSuspend
}

// tvLambdaMarker is ConeLambdaWithTypeVariableAsExpectedTypeAtom as a
// LambdaWithTypeVariableAsExpectedTypeMarker.
type tvLambdaMarker struct{ revisableMarker }

func (m tvLambdaMarker) ParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	return m.p.parameterTypesFromDeclaration, m.p.hasParameterTypesFromDeclaration
}
func (m tvLambdaMarker) UpdateParameterTypesFromDeclaration(types []sema.TypeId, ok bool) {
	m.p.parameterTypesFromDeclaration, m.p.hasParameterTypesFromDeclaration = types, ok
}
func (m tvLambdaMarker) ExtractLambdaParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	f := m.p.AnonymousFunction
	if f.IsLambda {
		if len(f.ValueParameterTypes) == 0 {
			return nil, false
		}
		return append([]sema.TypeId(nil), f.ValueParameterTypes...), true
	}
	v := append([]sema.TypeId(nil), f.ContextParameterTypes...)
	if f.ReceiverType != 0 {
		v = append(v, f.ReceiverType)
	}
	return append(v, f.ValueParameterTypes...), true
}
