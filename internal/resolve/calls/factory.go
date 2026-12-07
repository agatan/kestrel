package calls

// Port of CandidateFactory.kt via crates/kestrel_resolve/src/calls/candidate_factory.rs. Call
// refinement extensions (compiler plugins) are not supported.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// CandidateFactory is CandidateFactory.
// CandidateFactory holds the frozen storage of its base system and the arena its candidates'
// systems are created in.
type CandidateFactory struct {
	base  *inference.Storage
	arena *inference.Arena
}

// addSubsystemFromAtom is addSubsystemFromAtom: adds the constraint system of a nested call
// candidate.
func addSubsystemFromAtom(s *inference.System, a *Atom) bool {
	storage, ok := subsystemOfAtom(a)
	if storage != nil {
		s.AddOtherSystem(storage)
	}
	return ok
}

// subsystemOfAtom is the storage addSubsystemFromAtom adds (nil: none) and whether the atom is
// a nested call candidate.
func subsystemOfAtom(a *Atom) (*inference.Storage, bool) {
	switch a.Kind {
	case AtomWithCandidate:
		storage := a.Candidate.System().AsReadOnlyStorage()
		if storage.UsesOuterCS {
			return nil, true
		}
		return storage, true
	case AtomWithSingleChild:
		if a.SubAtom != nil {
			return subsystemOfAtom(a.SubAtom)
		}
	}
	return nil, false
}

// NewCandidateFactory is CandidateFactory(context, callInfo): the base system contains the
// systems of the not yet completed argument calls. Most calls have none: their base is the
// shared empty storage instead of a system of their own (freezing an empty system changes
// nothing).
func NewCandidateFactory(h Host, info *CallInfo) *CandidateFactory {
	if info.ContainingCandidateForCollectionLiteral != nil {
		return candidateFactoryForContainingCall(h, info.ContainingCandidateForCollectionLiteral, info)
	}
	arena := h.Arena().inference()
	var s *inference.System
	for _, a := range info.ArgumentAtoms {
		if storage, _ := subsystemOfAtom(a); storage != nil {
			if s == nil {
				s = h.Session().Inference.NewSystem(arena)
			}
			s.AddOtherSystem(storage)
		}
	}
	base := inference.EmptyStorage()
	if s != nil {
		base = s.AsReadOnlyStorage()
	}
	f := h.Arena().factory()
	f.base, f.arena = base, arena
	return f
}

// CandidateFactoryForCallableReferences is createForCallableReferences(context, containingCall).
func CandidateFactoryForCallableReferences(h Host, containing *Candidate) *CandidateFactory {
	return candidateFactoryForContainingCall(h, containing, nil)
}

func candidateFactoryForContainingCall(h Host, containing *Candidate, info *CallInfo) *CandidateFactory {
	s := h.Session().Inference.NewSystem(h.Arena().inference())
	s.SetBaseSystem(containing.System().CurrentStorage())
	if info != nil {
		for _, a := range info.ArgumentAtoms {
			addSubsystemFromAtom(s, a)
		}
	}
	f := h.Arena().factory()
	f.base, f.arena = s.AsReadOnlyStorage(), s.Arena()
	return f
}

func atomOfExpr(h Host, e *AtomExpr) *Atom {
	if e == nil {
		return nil
	}
	if e.Kind == AtomExprBody {
		return createRawAtomForExpr(h, e.Expr)
	}
	return leafAtom(*e)
}

func producesInapplicable(e *AtomExpr) bool {
	return e != nil && e.Kind == AtomExprImplicit && e.Value.ProducesInapplicableCandidate()
}

// CreateCandidate is createCandidate(callInfo, symbol, explicitReceiverKind, scope,
// dispatchReceiver, givenExtensionReceiver, objectsByName, isFromOriginalTypeInPresenceOfSmartCast).
func (f *CandidateFactory) CreateCandidate(h Host, info *CallInfo, symbol CandidateSymbol, explicitReceiverKind ExplicitReceiverKind, scope OriginScope,
	dispatchReceiver, givenExtensionReceiver *AtomExpr, objectsByName, isFromOriginalTypeInPresenceOfSmartCast bool) *Candidate {
	session := h.Session()
	symbol = unwrapIntegerOperatorSymbolIfNeeded(h, symbol, info)
	fromCompanion := false
	switch explicitReceiverKind {
	case ExtensionReceiverKind:
		fromCompanion = isCandidateFromCompanionObjectTypeScope(h, givenExtensionReceiver)
	case DispatchReceiverKind:
		fromCompanion = isCandidateFromCompanionObjectTypeScope(h, dispatchReceiver)
	}
	result := NewCandidate(h.Arena(), CandidateInit{Symbol: symbol, DispatchReceiver: atomOfExpr(h, dispatchReceiver), GivenExtensionReceiver: atomOfExpr(h, givenExtensionReceiver),
		ExplicitReceiverKind: explicitReceiverKind, BaseStorage: f.base, Arena: f.arena, CallInfo: info, OriginScope: scope, IsFromCompanionObjectTypeScope: fromCompanion,
		IsFromOriginalTypeInPresenceOfSmartCast: isFromOriginalTypeInPresenceOfSmartCast, Session: session})
	if info.CallSite.Kind == SiteCallableReference {
		if symbol.Kind == SymbolCallable {
			s := symbol.Callable
			switch s.Kind() {
			case sema.CallableValueParameter, sema.CallableLocalVariable, sema.CallableField:
				// A field that is not Java's is a backing field (FirBackingFieldSymbol).
				if s.Kind() != sema.CallableField || !s.Data().Origin.IsJava() {
					result.AddDiagnostic(&ResolutionDiagnostic{Kind: DUnsupported, Message: "References to variables aren't supported yet"})
				}
			case sema.CallableEnumEntry:
				result.AddDiagnostic(&ResolutionDiagnostic{Kind: DUnsupported, Message: "References to enum entries aren't supported"})
			}
		}
	} else if objectsByName && isRegularClassWithoutCompanion(h, symbol) {
		if !info.IsImplicitInvokeReceiver {
			result.AddDiagnostic(Diagnostic(DNoCompanionObject))
		} else {
			result.AddDiagnostic(Diagnostic(DInvokeReceiverNoCompanionObject))
		}
	}
	if r := info.CandidateForCommonInvokeReceiver; r != nil {
		for _, d := range r.Diagnostics() {
			if d.Kind == DInvokeReceiverNoCompanionObject {
				static := symbol.Kind == SymbolCallable && isStatic(symbol.Callable)
				if !static || !session.Supports(ts.CompanionBlocksAndExtensions) {
					result.AddDiagnostic(Diagnostic(DInvokeOnHiddenCompanionObject))
				}
				break
			}
		}
	}
	if info.Origin == hir.OriginOperator {
		normalized, has := symbol, true
		if symbol.IsFunction() {
			has = false
			if r := info.CandidateForCommonInvokeReceiver; r != nil && !r.Symbol().IsFunction() {
				normalized, has = r.Symbol(), true
			}
		}
		if has {
			result.AddDiagnostic(&ResolutionDiagnostic{Kind: DNotFunctionAsOperator, Symbol: normalized})
		}
	}
	for _, r := range []*AtomExpr{dispatchReceiver, givenExtensionReceiver} {
		if producesInapplicable(r) {
			result.AddDiagnostic(OfInaccessibleReceiver(r.Value))
		}
	}
	setSessionBase(h, f, result, true)
	return result
}

// setSessionBase: unless the base system uses an outer system, the candidate's system asks
// baseConstraintStorageForCandidate of the inference session current when the system is created
// (the lazy Candidate.system reads bodyResolveContext.inferenceSession then).
func setSessionBase(h Host, f *CandidateFactory, c *Candidate, withPCLA bool) {
	if f.base.UsesOuterCS {
		return
	}
	if c.system != nil {
		panic("calls: system already created")
	}
	c.sessionHost, c.sessionWithPCLA = h, withPCLA
}

// sessionBase is baseConstraintStorageForCandidate of the inference session current now (nil:
// none, or no session base was set).
func (c *Candidate) sessionBase() *inference.Storage {
	h := c.sessionHost
	if h == nil {
		return nil
	}
	is := h.InferenceSession()
	if is == nil {
		return nil
	}
	switch {
	case is.PCLA != nil:
		if !c.sessionWithPCLA || is.PCLA.MightBeAnalyzedAndCompletedIndependently(h, c) {
			return nil
		}
		return is.PCLA.CommonSystem().CurrentStorage()
	case is.Delegate != nil:
		if !is.Delegate.BaseForCandidate(c) {
			return nil
		}
		return is.Delegate.CurrentStorage()
	}
	return nil
}

// CreateErrorCandidate is createErrorCandidate(callInfo, diagnostic).
func (f *CandidateFactory) CreateErrorCandidate(h Host, info *CallInfo, d *ConeCallDiagnostic) *Candidate {
	var symbol CandidateSymbol
	switch info.CallKind {
	case KindVariableAccess:
		symbol = CandidateSymbol{Kind: SymbolErrorProperty}
	case KindFunction, KindDelegatingConstructorCall, KindCallableReference, KindCollectionLiteral:
		symbol = CandidateSymbol{Kind: SymbolErrorFunction}
	default:
		panic("calls: error candidate for an unexpected call kind")
	}
	copied := *info
	c := NewCandidate(h.Arena(), CandidateInit{Symbol: symbol, BaseStorage: f.base, Arena: f.arena, CallInfo: &copied, Session: h.Session()})
	kind := sema.ErrorKind{Tag: sema.ErrOther, Text: "error candidate"}
	if d.IsUnresolvedName() {
		kind.Tag = sema.ErrCannotBeResolved
	}
	c.extra().errorSymbolType = sema.ErrorType(kind)
	// Only the delegate session's base: error candidates joining the PCLA common system are not
	// written back by the PCLA completion yet.
	setSessionBase(h, f, c, false)
	return c
}

// isRegularClassWithoutCompanion is isRegularClassWithoutCompanion.
func isRegularClassWithoutCompanion(h Host, symbol CandidateSymbol) bool {
	if symbol.Kind != SymbolClass {
		return false
	}
	class, ok := fullyExpandedClass(h, symbol.Class)
	if !ok {
		return false
	}
	if k, ok := classKindOf(class); ok && k == sema.KindObject {
		return false
	}
	companion, ok := companionObjectSymbol(h, class)
	if !ok {
		return true
	}
	s := h.Session()
	return s.Supports(ts.SkipHiddenObjectsInResolution) && isClassDeprecatedHidden(companion, s.Resolver.Language(s.SessionId).LanguageVersion)
}

// fullyExpandedClass is fullyExpandedClass(session) of a class-like symbol.
func fullyExpandedClass(h Host, c sema.ClassSymbol) (sema.ClassSymbol, bool) {
	s := h.Session()
	for range 32 {
		if c.Data().Like.Tag != sema.LikeTypeAlias {
			return c, true
		}
		e, ok := s.Resolver.AliasExpansion(c)
		if !ok {
			return 0, false
		}
		x := s.Ctx.FullyExpandedType(e)
		if x.Kind() != sema.KClass {
			return 0, false
		}
		if c, ok = s.Resolver.ClassLike(s.SessionId, x.ClassId()); !ok {
			return 0, false
		}
	}
	return 0, false
}

// companionObjectSymbol is companionObjectSymbol.
func companionObjectSymbol(h Host, c sema.ClassSymbol) (sema.ClassSymbol, bool) {
	name := c.Data().CompanionName()
	if name == 0 {
		return 0, false
	}
	s := h.Session()
	return s.Resolver.ClassLike(s.SessionId, c.ClassId().Nested(name))
}

// isCandidateFromCompanionObjectTypeScope is isCandidateFromCompanionObjectTypeScope.
func isCandidateFromCompanionObjectTypeScope(h Host, e *AtomExpr) bool {
	if e == nil || e.Kind != AtomExprBody {
		return false
	}
	unwrapped := e.Expr
	if k := h.ExprKind(e.Expr); k.Tag == ExprSmartCast {
		unwrapped = k.Original
	}
	k := h.ExprKind(unwrapped)
	if k.Tag != ExprResolvedQualifier {
		return false
	}
	t := h.ResolvedType(e.Expr)
	if t.Kind() != sema.KClass || k.Qualifier.Symbol == 0 {
		return false
	}
	c, ok := fullyExpandedClass(h, k.Qualifier.Symbol)
	if !ok {
		return false
	}
	companion, ok := companionObjectSymbol(h, c)
	return ok && companion.ClassId() == t.ClassId()
}

// unwrapIntegerOperatorSymbolIfNeeded: a wrapped integer operator applies only when the first
// argument is an integer literal or an integer operator call.
func unwrapIntegerOperatorSymbolIfNeeded(h Host, symbol CandidateSymbol, info *CallInfo) CandidateSymbol {
	if symbol.Kind != SymbolCallable || len(signatureOf(symbol.Callable).ValueParameters) == 0 {
		return symbol
	}
	original := originalForWrappedIntegerOperator(symbol.Callable)
	if original == 0 {
		return symbol
	}
	if len(info.Arguments) != 0 {
		a := info.Arguments[0].Expr
		switch k := h.ExprKind(a); k.Tag {
		case ExprIntegerLiteralOperatorCall:
			return symbol
		case ExprLiteral:
			if h.ResolvedType(a).Kind() == sema.KIntegerLiteral {
				return symbol
			}
		}
	}
	return CallableCandidate(original)
}
