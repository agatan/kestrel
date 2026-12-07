package calls

// Port of FirCallResolver.kt, the qualifier parts of QualifierReceiver.kt, ResolveUtils.kt
// (buildResolvedQualifierForClass, typeForQualifier) and QualifiedNameResolution.kt
// (resolveRootPartOfQualifier, continueQualifier), via crates/kestrel_resolve/src/calls/call_resolver.rs.
// Results are values: the FirNamedReference upstream stores into the callee becomes a
// NamedReference that body resolution writes into its resolved tree.

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// NamedReferenceKind tags a NamedReference.
type NamedReferenceKind uint8

const (
	// RefResolved is FirResolvedNamedReference created without completion (local variables,
	// properties without type parameters).
	RefResolved NamedReferenceKind = iota
	// RefWithCandidate is FirNamedReferenceWithCandidate: to be completed.
	RefWithCandidate
	// RefError is FirErrorReferenceWithCandidate.
	RefError
)

// NamedReference is the resolved callee (FirNamedReference subclasses).
type NamedReference struct {
	Kind       NamedReferenceKind
	Name       sema.Name
	Symbol     CandidateSymbol
	Source     sema.Source
	Candidate  *Candidate
	Diagnostic *ConeCallDiagnostic
}

// resolutionResult is ResolutionResult.
type resolutionResult struct {
	info                 *CallInfo
	applicability        inference.CandidateApplicability
	candidates           []*Candidate
	forwardedDiagnostics []*ResolutionDiagnostic
}

// CallResolutionResult is the result of ResolveCallAndSelectCandidate.
type CallResolutionResult struct {
	Reference NamedReference
	// ImplicitInvoke is the call info of the selected candidate when it differs from the call's
	// (the call was resolved to an implicit invoke; nil: none).
	ImplicitInvoke *CallInfo
	// ForwardedDiagnostics (ImplicitPropertyTypeMakesBehaviorOrderDependant).
	ForwardedDiagnostics []*ResolutionDiagnostic
	// NumCandidates is the number of candidates the tower collected (set only when the
	// counters are on: KESTREL_PERF_COUNTERS).
	NumCandidates int
}

// reduceCandidates is reduceCandidates(collector).
func reduceCandidates(h Host, collector *CandidateCollector) ([]*Candidate, inference.CandidateApplicability) {
	candidates := slices.Clone(collector.BestCandidates())
	current := collector.CurrentApplicability
	if collector.IsSuccess() {
		return chooseMostSpecific(h, candidates), current
	}
	if len(candidates) == 0 {
		return candidates, current
	}
	// Group by the worst applicability after full processing; take the least bad group.
	type group struct {
		a  inference.CandidateApplicability
		cs []*Candidate
	}
	var groups []group
	for _, c := range candidates {
		FullyProcessCandidate(h, c)
		a := inference.Resolved
		for _, d := range c.Diagnostics() {
			a = min(a, d.Applicability())
		}
		found := false
		for i := range groups {
			if groups[i].a == a {
				groups[i].cs = append(groups[i].cs, c)
				found = true
				break
			}
		}
		if !found {
			groups = append(groups, group{a, []*Candidate{c}})
		}
	}
	best := groups[0]
	for _, g := range groups[1:] {
		if g.a >= best.a {
			best = g
		}
	}
	return chooseMostSpecific(h, best.cs), best.a
}

func chooseMostSpecific(h Host, list []*Candidate) []*Candidate {
	if len(list) == 1 {
		return list
	}
	return ChooseMaximallySpecificCandidates(h, list)
}

// collectCandidates is collectCandidates(qualifiedAccess, name, forceCallKind, ...); force 0
// with hasForce false for none.
func collectCandidates(h Host, in *CallInfoInit, force CallKind, hasForce bool) resolutionResult {
	kind := in.CallKind
	if hasForce {
		kind = force
	}
	isFunction := in.CallSite.Kind == SiteFunctionCall
	init := *in
	init.CallKind = kind
	if !isFunction && !(hasForce && force == KindFunction) {
		init.TypeArguments = nil
	}
	if !isFunction {
		init.Arguments = nil
	}
	info := NewCallInfo(h, init)
	collector := NewCandidateCollector(h.Arena())
	// Candidates whose arguments certainly do not fit are rejected before their constraint
	// systems are built (only for calls whose arguments are all plain resolved expressions, so a
	// candidate's argument check touches nothing but the candidate). A rejected candidate cannot
	// succeed, so a successful resolution decides as a full run (see fastRejects). When the
	// resolution fails, the failing candidates make the diagnostics: the rejected ones are
	// checked in full then.
	var rejects fastRejects
	if allPlainArguments(info) {
		info.fastRejects = &rejects
	}
	RunResolver(h, info, collector, nil)
	// Later processing (completion, the full checks below) never pre-checks: derived infos
	// share the state.
	rejects.done = true
	if len(rejects.candidates) != 0 && !collector.CurrentApplicability.IsSuccess() {
		rejects.checkInFull(h, collector)
	}
	// The rejected candidates and the supertype classes are not needed past this point (the
	// call info is kept with the results; derived infos keep only the done state).
	rejects.candidates, rejects.supers = nil, nil
	info.fastRejects = nil
	candidates, applicability := reduceCandidates(h, collector)
	if !h.Session().Supports(ts.EagerLambdaAnalysis) {
		candidates = reduceCandidatesByLambdaReturnType(h, collector.BestCandidates(), candidates)
	}
	return resolutionResult{info: info, applicability: applicability, candidates: candidates, forwardedDiagnostics: slices.Clone(collector.ForwardedDiagnostics)}
}

// ResolveCallAndSelectCandidate is FirCallResolver.resolveCallAndSelectCandidate(functionCall,
// resolutionMode).
func ResolveCallAndSelectCandidate(h Host, in CallInfoInit, calleeSource sema.Source) CallResolutionResult {
	name := in.Name
	result := collectCandidates(h, &in, 0, false)
	var forceCandidates []*Candidate
	if len(result.candidates) == 0 {
		if r := collectCandidates(h, &in, KindVariableAccess, true); len(r.candidates) != 0 {
			forceCandidates = r.candidates
		}
	}
	var expectedKind *CallKind
	if forceCandidates != nil {
		k := KindVariableAccess
		expectedKind = &k
	}
	reference := createResolvedNamedReference(h, calleeSource, name, result.info, result.candidates, result.applicability, result.info.ExplicitReceiver, true, expectedKind, forceCandidates)
	var candidate *Candidate
	if reference.Kind == RefWithCandidate {
		candidate = reference.Candidate
		candidate.UpdateSourcesOfReceivers()
	}
	var implicitInvoke *CallInfo
	if candidate != nil && (candidate.CallInfo.Name != result.info.Name || !sameExplicitReceiver(candidate.CallInfo.ExplicitReceiver, result.info.ExplicitReceiver)) {
		implicitInvoke = candidate.CallInfo
	}
	explicit := result.info.ExplicitReceiver
	if implicitInvoke != nil {
		explicit = implicitInvoke.ExplicitReceiver
	}
	if receiver, q, ok := qualifierReceiver(h, explicit); ok {
		if candidate != nil {
			if !candidate.IsFromCompanionObjectTypeScope {
				h.MarkQualifierResolvedToCompanionRecentlyFixed(receiver)
			}
			if candidate.IsSuccessful() && !isUsedAsExpressionReceiverIn(h, receiver, candidate) {
				h.MarkQualifierNotUsedAsExpression(receiver)
			}
		} else if len(result.candidates) == 0 && q.ResolvedToCompanionObject {
			// An unresolved name: no candidate used the companion object of the qualifier, so
			// it is not accessed (no deprecation of a hidden companion is reported,
			// kt82555/propertyInCompanionVsDeprecatedClassWithHiddenCompanion.kt).
			h.MarkQualifierNotUsedAsExpression(receiver)
		}
		// An implicit invoke on an explicit companion (Owner.Companion()): Owner was not
		// processed yet.
		if q.HasExplicitParent {
			h.MarkQualifierNotUsedAsExpression(q.ExplicitParent)
		}
	}
	out := CallResolutionResult{Reference: reference, ImplicitInvoke: implicitInvoke, ForwardedDiagnostics: result.forwardedDiagnostics}
	if perfcount.On {
		out.NumCandidates = len(result.candidates)
	}
	return out
}

func sameExplicitReceiver(a, b *ExplicitReceiver) bool {
	if a == nil || b == nil {
		return a == b
	}
	return *a == *b
}

// VariableAccessKind tags a VariableAccessResult.
type VariableAccessKind uint8

const (
	// AccessQualifier: a qualifier (package/class/object).
	AccessQualifier VariableAccessKind = iota
	// AccessReifiedTypeParameter is FirResolvedReifiedParameterReference.
	AccessReifiedTypeParameter
	// AccessReference: the access with its resolved callee.
	AccessReference
)

// VariableAccessResult is the result of ResolveVariableAccessAndSelectCandidate.
type VariableAccessResult struct {
	Kind          VariableAccessKind
	Qualifier     ResolvedQualifier
	TypeParameter sema.TypeParamId
	Reference     NamedReference
}

// ResolveVariableAccessAndSelectCandidate is FirCallResolver.resolveVariableAccessAndSelectCandidate.
func ResolveVariableAccessAndSelectCandidate(h Host, in CallInfoInit, calleeSource sema.Source, isUsedAsReceiver bool) VariableAccessResult {
	name := in.Name
	basic := collectCandidates(h, &in, 0, false)
	var explicitQualifierExpr ExprRef
	var explicitQualifier *ResolvedQualifier
	if er := in.ExplicitReceiver; er != nil && !er.IsStub {
		if k := h.ExprKind(unwrapSmartCast(h, er.Expr)); k.Tag == ExprResolvedQualifier {
			explicitQualifierExpr, explicitQualifier = er.Expr, k.Qualifier
		}
	}
	if (isUsedAsReceiver || !basic.applicability.IsSuccess()) && explicitQualifier != nil {
		if q, a, ok := continueQualifier(h, explicitQualifier, explicitQualifierExpr, name, calleeSource, qualifierTypeArguments(in.TypeArguments)); ok {
			if a == inference.Resolved || !basic.applicability.IsSuccess() {
				h.MarkQualifierNotUsedAsExpression(unwrapSmartCast(h, explicitQualifierExpr))
				return VariableAccessResult{Kind: AccessQualifier, Qualifier: q}
			}
		}
	}
	result := basic
	if in.ExplicitReceiver == nil {
		allClassLike := true
		for _, c := range result.candidates {
			if c.Symbol().Kind != SymbolClass {
				allClassLike = false
				break
			}
		}
		if !result.applicability.IsSuccess() || (isUsedAsReceiver && allClassLike) {
			if q, a, ok := resolveRootPartOfQualifier(h, name, calleeSource, qualifierTypeArguments(in.TypeArguments), isUsedAsReceiver); ok {
				if a == inference.Resolved || !result.applicability.IsSuccess() {
					return VariableAccessResult{Kind: AccessQualifier, Qualifier: q}
				}
			}
		}
	}
	functionCallExpected := false
	if len(result.candidates) == 0 {
		if r := collectCandidates(h, &in, KindFunction, true); len(r.candidates) != 0 {
			result, functionCallExpected = r, true
		}
	}
	var expectedKind *CallKind
	if functionCallExpected {
		k := KindFunction
		expectedKind = &k
	}
	reference := createResolvedNamedReference(h, calleeSource, name, result.info, result.candidates, result.applicability, in.ExplicitReceiver, true, expectedKind, nil)
	if receiver, _, ok := qualifierReceiver(h, in.ExplicitReceiver); ok {
		all := len(result.candidates) != 0
		for _, c := range result.candidates {
			if !isUsedAsExpressionReceiverIn(h, receiver, c) {
				all = false
				break
			}
		}
		if !all {
			h.MarkQualifierNotUsedAsExpression(receiver)
		}
	}
	var referenced CandidateSymbol
	hasReferenced := true
	switch reference.Kind {
	case RefResolved:
		referenced = reference.Symbol
	case RefWithCandidate:
		referenced = reference.Candidate.Symbol()
	default:
		hasReferenced = false
	}
	if hasReferenced {
		switch referenced.Kind {
		case SymbolClass:
			var parent ExprRef
			if explicitQualifier != nil {
				parent = explicitQualifierExpr
			}
			// typeArgumentsForQualifier = qualifiedAccess.typeArguments (A<Int>::foo).
			q := buildResolvedQualifierForClass(h, referenced.Class, calleeSource, parent, explicitQualifier != nil, qualifierTypeArguments(in.TypeArguments))
			// diagnostic ?: extractNestedClassAccessDiagnostic(source, explicitReceiver, symbol).
			if reference.Diagnostic == nil {
				if _, rq, ok := qualifierReceiver(h, in.ExplicitReceiver); ok && len(rq.TypeArguments) != 0 {
					q.NestedClassAccessedViaInstanceReference, q.HasNestedClassAccessedViaInstanceReference = calleeSource, true
				}
			}
			return VariableAccessResult{Kind: AccessQualifier, Qualifier: q}
		case SymbolTypeParameter:
			if referenced.Param.Data().IsReified && reference.Diagnostic == nil {
				return VariableAccessResult{Kind: AccessReifiedTypeParameter, TypeParameter: referenced.Param}
			}
		}
	}
	if len(result.candidates) == 1 {
		result.candidates[0].UpdateSourcesOfReceivers()
	}
	return VariableAccessResult{Kind: AccessReference, Reference: reference}
}

func unwrapSmartCast(h Host, e ExprRef) ExprRef {
	if k := h.ExprKind(e); k.Tag == ExprSmartCast {
		return k.Original
	}
	return e
}

// ResolveCallableReference is FirCallResolver.resolveCallableReference(containingCallCandidate,
// atom, hasSyntheticOuterCall).
func ResolveCallableReference(h Host, containing *Candidate, atom *PostponedAtom, hasSyntheticOuterCall bool) (inference.CandidateApplicability, bool) {
	if !atom.State.NeedsResolution() {
		panic("calls: callable reference resolved twice")
	}
	k := h.ExprKind(atom.Expr)
	if k.Tag != ExprCallableReference {
		panic("calls: callable reference expression expected")
	}
	reference := k.CallableReference
	var expected sema.TypeId
	if t := atom.ExpectedTypeOf(); t != 0 {
		expected = ts.SubstituteOrSelf(containing.System().BuildCurrentSubstitutor(), h.Session().Ctx, t)
	}
	init := CallInfoInit{CallSite: CallSite{Kind: SiteCallableReference, Expr: atom.Expr}, CallKind: KindCallableReference, Name: reference.Name,
		ResolutionMode: ContextIndependent, Origin: hir.OriginRegular}
	if reference.HasExplicitReceiver {
		init.ExplicitReceiver = &ExplicitReceiver{Expr: reference.ExplicitReceiver}
	}
	info := NewCallInfo(h, init)
	info.CallableReference = &CallableReferenceData{ExpectedType: expected, LhsAsType: atom.LhsAsType, HasSyntheticOuterCall: hasSyntheticOuterCall}
	collector := NewCandidateCollector(h.Arena())
	factory := CandidateFactoryForCallableReferences(h, containing)
	h.WithCallableReferenceTowerDataContext(atom.Expr, func(h Host) { RunResolver(h, info, collector, factory) })
	reduced, applicability := reduceCandidates(h, collector)
	anyUnsuccessful := slices.ContainsFunc(reduced, func(c *Candidate) bool { return !c.IsSuccessful() })
	if len(reduced) == 0 || anyUnsuccessful {
		var d *ConeCallDiagnostic
		switch {
		case applicability == inference.K2Unsupported:
			d = CreateConeDiagnosticForCandidateWithError(applicability, reduced[0])
		case len(reduced) > 1:
			d = &ConeCallDiagnostic{Kind: ConeAmbiguity, Name: info.Name, Applicability: applicability, Candidates: reduced, CandidateErrors: make([]*ConeCallDiagnostic, len(reduced))}
			for i, c := range reduced {
				d.CandidateErrors[i] = CreateConeDiagnosticForCandidateWithError(c.LowestApplicability(), c)
			}
		case len(reduced) == 1:
			d = CreateConeDiagnosticForCandidateWithError(applicability, reduced[0])
		default:
			d = &ConeCallDiagnostic{Kind: ConeUnresolvedName, Name: info.Name}
			// An unresolved name: the companion object of a qualifier LHS is not accessed.
			if receiver, q, ok := qualifierReceiver(h, info.ExplicitReceiver); ok && q.ResolvedToCompanionObject {
				h.MarkQualifierNotUsedAsExpression(receiver)
			}
		}
		initializeResultingReference(atom, buildReferenceWithErrorCandidate(h, info, d, reference.CalleeSource))
		return applicability, false
	}
	if len(reduced) > 1 {
		if atom.IsPostponedBecauseOfAmbiguity() {
			d := &ConeCallDiagnostic{Kind: ConeAmbiguity, Name: info.Name, Applicability: applicability, Candidates: reduced, CandidateErrors: make([]*ConeCallDiagnostic, len(reduced))}
			initializeResultingReference(atom, buildReferenceWithErrorCandidate(h, info, d, reference.CalleeSource))
			return applicability, false
		}
		atom.State = PostponedBecauseOfAmbiguity
		return applicability, true
	}
	chosen := reduced[0]
	chosen.UpdateSourcesOfReceivers()
	// The reference candidate's system is a superset of the containing call's one
	// (CandidateFactory.createForCallableReferences): apply it back.
	containing.System().ReplaceContentWith(chosen.System().CurrentStorage())
	initializeResultingReference(atom, createResolvedNamedReference(h, reference.CalleeSource, info.Name, info, reduced, applicability, nil, false, nil, nil))
	atom.ResultingTypeForCallableReference = chosen.ResultingTypeForCallableReference()
	return applicability, true
}

// initializeResultingReference is ConeResolvedCallableReferenceAtom.initializeResultingReference.
func initializeResultingReference(atom *PostponedAtom, r NamedReference) {
	if atom.ResultingReference != nil {
		panic("calls: resultingReference already initialized")
	}
	atom.ResultingReference = &r
	atom.State = ResolvedReference
}

// ResolveDelegatingConstructorCall is FirCallResolver.resolveDelegatingConstructorCall(call,
// constructedType, derivedClass); constructedType and outerType 0 for none.
func ResolveDelegatingConstructorCall(h Host, in CallInfoInit, constructedType, outerType sema.TypeId, calleeSource sema.Source, isSuper bool) NamedReference {
	info := NewCallInfo(h, in)
	if constructedType == 0 {
		return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeErroneousDelegatedConstructorCall}, calleeSource)
	}
	collector := NewCandidateCollector(h.Arena())
	RunResolverForDelegatingConstructor(h, info, constructedType, outerType, collector)
	reduced, applicability := reduceCandidates(h, collector)
	// classLikeBySuperRef?.isInterface: a super call to an interface has no constructor.
	if len(reduced) == 0 && isSuper && constructedType.Kind() == sema.KClass {
		ss := h.Session()
		if class, ok := ss.Resolver.ClassLike(ss.SessionId, constructedType.ClassId()); ok {
			if e, ok := fullyExpandedClass(h, class); ok {
				if k, ok := classKindOf(e); ok && k == sema.KindInterface {
					return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeNoConstructor}, calleeSource)
				}
			}
		}
	}
	reference := createResolvedNamedReference(h, calleeSource, info.Name, info, reduced, applicability, nil, true, nil, nil)
	if len(reduced) == 1 {
		reduced[0].UpdateSourcesOfReceivers()
	}
	return reference
}

// IllegalAnnotationReference is FirCallResolver.resolveAnnotationCall for an annotation type
// that is a class type without a class symbol: ConeIllegalAnnotationError.
func IllegalAnnotationReference(h Host, in CallInfoInit, calleeSource sema.Source) NamedReference {
	info := NewCallInfo(h, in)
	return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeIllegalAnnotation, Name: info.Name}, calleeSource)
}

// ResolveAnnotationCall is FirCallResolver.resolveAnnotationCall: resolution against the primary
// constructor of the annotation class (runResolutionForGivenSymbol); annotationClass 0 for none.
func ResolveAnnotationCall(h Host, in CallInfoInit, annotationClass sema.ClassSymbol, calleeSource sema.Source) NamedReference {
	info := NewCallInfo(h, in)
	if annotationClass == 0 {
		return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeUnresolvedName, Name: info.Name}, calleeSource)
	}
	expanded, ok := AnnotationClassOf(h, annotationClass)
	if !ok {
		return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeIllegalAnnotation, Name: info.Name}, calleeSource)
	}
	constructor, ok := AnnotationConstructor(h, expanded)
	if !ok {
		return buildReferenceWithErrorCandidate(h, info, &ConeCallDiagnostic{Kind: ConeNoConstructor}, calleeSource)
	}
	f := NewCandidateFactory(h, info)
	c := f.CreateCandidate(h, info, CandidateSymbol{Kind: SymbolCallable, Callable: constructor}, NoExplicitReceiver, OriginScope{}, nil, nil, false, false)
	a := ProcessCandidate(h, c, true, false)
	return createResolvedNamedReference(h, calleeSource, info.Name, info, []*Candidate{c}, a, nil, true, nil, nil)
}

// AnnotationClassOf is the annotation class of an annotation type
// (getCorrespondingClassSymbolOrNull with classKind == ANNOTATION_CLASS), fully expanded.
func AnnotationClassOf(h Host, class sema.ClassSymbol) (sema.ClassSymbol, bool) {
	c, ok := fullyExpandedClass(h, class)
	if !ok {
		return 0, false
	}
	k, ok := classKindOf(c)
	return c, ok && k == sema.KindAnnotationClass
}

// AnnotationConstructor is getAnnotationConstructorSymbol: the primary constructor of an
// annotation class.
func AnnotationConstructor(h Host, class sema.ClassSymbol) (sema.CallableSymbol, bool) {
	var primary sema.CallableSymbol
	h.Session().Scopes.DeclaredMemberScope(class).ProcessDeclaredConstructors(func(c sema.CallableSymbol) {
		if primary == 0 {
			primary = c
		}
	})
	return primary, primary != 0
}

// createResolvedNamedReference is createResolvedNamedReference(...); expectedCallKind nil for
// none.
func createResolvedNamedReference(h Host, source sema.Source, name sema.Name, info *CallInfo, candidates []*Candidate, applicability inference.CandidateApplicability,
	explicit *ExplicitReceiver, resolvedWithoutCandidateForLocalVariables bool, expectedCallKind *CallKind, expectedCandidates []*Candidate) NamedReference {
	diagnosticOrNull := func() *ConeCallDiagnostic {
		switch len(candidates) {
		case 0:
			if name.String() == "invoke" && explicit != nil && !explicit.IsStub {
				if k := h.ExprKind(explicit.Expr); k.Tag == ExprLiteral {
					return &ConeCallDiagnostic{Kind: ConeFunctionExpected, Expression: k.RenderedValue, Type: h.ResolvedType(explicit.Expr)}
				}
			}
			d := &ConeCallDiagnostic{Kind: ConeUnresolvedName, Name: name, OperatorToken: info.OperatorToken()}
			if explicit != nil && !explicit.IsStub && h.ExprKind(explicit.Expr).Tag != ExprResolvedQualifier {
				d.ReceiverType = h.ResolvedType(explicit.Expr)
			}
			return d
		case 1:
			if c := candidates[0]; !c.IsSuccessful() {
				return CreateConeDiagnosticForCandidateWithError(applicability, c)
			}
			return nil
		}
		d := &ConeCallDiagnostic{Kind: ConeAmbiguity, Name: name, Applicability: applicability, Candidates: candidates, CandidateErrors: make([]*ConeCallDiagnostic, len(candidates))}
		for i, c := range candidates {
			if !c.IsSuccessful() {
				d.CandidateErrors[i] = CreateConeDiagnosticForCandidateWithError(c.LowestApplicability(), c)
			}
		}
		return d
	}
	var diagnostic *ConeCallDiagnostic
	switch {
	case expectedCallKind == nil:
		diagnostic = diagnosticOrNull()
	case *expectedCallKind == KindFunction:
		hasValueParameters := slices.ContainsFunc(candidates, func(c *Candidate) bool {
			s := c.Symbol()
			return s.Kind == SymbolCallable && len(signatureOf(s.Callable).ValueParameters) != 0
		})
		diagnostic = &ConeCallDiagnostic{Kind: ConeFunctionCallExpected, Name: name, HasValueParameters: hasValueParameters, Original: diagnosticOrNull()}
	default:
		var single *Candidate
		if len(expectedCandidates) == 1 {
			single = expectedCandidates[0]
		}
		var symbol CandidateSymbol
		hasSymbol := single != nil
		if hasSymbol {
			symbol = single.Symbol()
			if symbol.Kind == SymbolClass {
				if e, ok := fullyExpandedClass(h, symbol.Class); ok {
					symbol.Class = e
				}
			}
		}
		if hasSymbol && symbol.Kind == SymbolClass && symbol.Class.Data().Like.Tag == sema.LikeClass {
			diagnostic = &ConeCallDiagnostic{Kind: ConeResolutionToClassifier, Candidate: single, Class: symbol.Class}
			break
		}
		var receiverType sema.TypeId
		if explicit != nil && !explicit.IsStub {
			receiverType = h.ResolvedType(explicit.Expr)
		}
		if receiverType != 0 && !ts.IsUnit(receiverType) {
			var declarationType sema.TypeId
			if hasSymbol && symbol.Kind == SymbolCallable {
				declarationType = h.ReturnType(symbol.Callable)
			}
			if single != nil && !single.IsSuccessful() && declarationType != 0 && h.Session().Ctx.IsSomeFunctionType(declarationType) {
				diagnostic = CreateConeDiagnosticForCandidateWithError(single.LowestApplicability(), single)
			} else {
				t := declarationType
				if t == 0 {
					t = receiverType
				}
				diagnostic = &ConeCallDiagnostic{Kind: ConeFunctionExpected, Expression: name.String(), Type: t}
			}
		} else if single != nil && !single.IsSuccessful() {
			diagnostic = CreateConeDiagnosticForCandidateWithError(single.LowestApplicability(), single)
		} else {
			diagnostic = &ConeCallDiagnostic{Kind: ConeUnresolvedName, Name: name, OperatorToken: info.OperatorToken()}
		}
	}
	if diagnostic != nil {
		if len(candidates) == 1 && !diagnostic.IsUnresolvedOrHidden() {
			return NamedReference{Kind: RefError, Name: name, Diagnostic: diagnostic, Candidate: candidates[0], Source: source}
		}
		return buildReferenceWithErrorCandidate(h, info, diagnostic, source)
	}
	c := candidates[0]
	s := c.Symbol()
	variableWithoutTypeParameters := s.Kind == SymbolCallable && s.IsVariable() && (s.Callable.Kind() != sema.CallableProperty || len(s.Callable.Data().TypeParameters) == 0)
	receiverIsIntegerLiteral := explicit != nil && !explicit.IsStub && h.ResolvedType(explicit.Expr).Kind() == sema.KIntegerLiteral
	if !c.UsedOuterCS() && resolvedWithoutCandidateForLocalVariables && !receiverIsIntegerLiteral && variableWithoutTypeParameters &&
		!c.DoesResolutionResultOverrideOtherToPreserveCompatibility() {
		return NamedReference{Kind: RefResolved, Name: name, Symbol: s, Source: source, Candidate: c}
	}
	return NamedReference{Kind: RefWithCandidate, Candidate: c, Name: name, Symbol: s, Source: source}
}

// buildReferenceWithErrorCandidate is buildReferenceWithErrorCandidate /
// createErrorReferenceWithErrorCandidate: an error candidate processed without stopping on
// errors, so that its arguments become atoms.
func buildReferenceWithErrorCandidate(h Host, info *CallInfo, d *ConeCallDiagnostic, source sema.Source) NamedReference {
	c := NewCandidateFactory(h, info).CreateErrorCandidate(h, info, d)
	// Not processed (its lambdas are then analyzed by analyzeRemainingLambdaArguments):
	// - inside a PCLA lambda: the variables of the error candidate's lambdas would join the
	//   common system, which does not write error candidates back yet;
	// - for an ambiguity between successful candidates under EagerLambdaAnalysis, which is not
	//   ported.
	is := h.InferenceSession()
	inPCLA := is != nil && is.PCLA != nil
	unportedEagerLambdaAmbiguity := d.Kind == ConeAmbiguity && d.Applicability.IsSuccess() && h.Session().Supports(ts.EagerLambdaAnalysis)
	if !inPCLA && !unportedEagerLambdaAmbiguity {
		ProcessCandidate(h, c, false, false)
	}
	return NamedReference{Kind: RefError, Name: info.Name, Diagnostic: d, Candidate: c, Source: source}
}

// ----------------------------------------------------------------------------- qualifiers

// typeForQualifier is typeForQualifier / initTypeAndObjectAccess: (type, accessed object,
// resolved to companion, can be value).
func typeForQualifier(h Host, symbol sema.ClassSymbol) (sema.TypeId, sema.ClassSymbol, bool, bool) {
	unit := ts.Standard().Unit
	if symbol == 0 {
		return unit, 0, false, false
	}
	class, ok := fullyExpandedClass(h, symbol)
	if !ok {
		return unit, 0, false, false
	}
	if k, ok := classKindOf(class); ok && (k == sema.KindObject || k == sema.KindEnumEntry) {
		return memberscope.DefaultType(class), class, false, true
	}
	if companion, ok := companionObjectSymbol(h, class); ok {
		return memberscope.DefaultType(companion), companion, true, true
	}
	return unit, 0, false, false
}

// isUsedAsExpressionReceiverIn is FirResolvedQualifier.isUsedAsExpressionReceiverIn(candidate).
func isUsedAsExpressionReceiverIn(h Host, qualifier ExprRef, c *Candidate) bool {
	is := func(a *Atom) bool {
		return a != nil && a.Expr.Kind == AtomExprBody && unwrapSmartCast(h, a.Expr.Expr) == qualifier
	}
	s := c.Symbol()
	static := s.Kind == SymbolCallable && isStatic(s.Callable)
	return (is(c.DispatchReceiver()) && !static) || is(c.ChosenExtensionReceiver())
}

// qualifierReceiver is the explicit receiver when it is a (possibly smart cast)
// FirResolvedQualifier.
func qualifierReceiver(h Host, r *ExplicitReceiver) (ExprRef, *ResolvedQualifier, bool) {
	if r == nil || r.IsStub {
		return 0, nil, false
	}
	e := unwrapSmartCast(h, r.Expr)
	if k := h.ExprKind(e); k.Tag == ExprResolvedQualifier {
		return e, k.Qualifier, true
	}
	return 0, nil, false
}

// qualifierTypeArguments is qualifiedAccess.typeArguments as qualifier type arguments: a
// placeholder projection becomes an invariant error type.
func qualifierTypeArguments(args []TypeArgument) []sema.Projection {
	if len(args) == 0 {
		return nil
	}
	out := make([]sema.Projection, len(args))
	for i, a := range args {
		switch a.Kind {
		case TypeArgType:
			switch a.Variance {
			case sema.In:
				out[i] = sema.InOf(a.Type)
			case sema.Out:
				out[i] = sema.OutOf(a.Type)
			default:
				out[i] = sema.InvariantOf(a.Type)
			}
		case TypeArgStar:
			out[i] = sema.Projection{Kind: sema.ProjStar}
		default:
			// ConePlaceholderProjectionInQualifierResolution
			out[i] = sema.InvariantOf(sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Type argument inference is not supported for qualifier resolution"}))
		}
	}
	return out
}

// buildResolvedQualifierForClass is buildResolvedQualifierForClass(symbol, source,
// explicitParent, typeArguments).
func buildResolvedQualifierForClass(h Host, symbol sema.ClassSymbol, source sema.Source, explicitParent ExprRef, hasParent bool, typeArguments []sema.Projection) ResolvedQualifier {
	id := symbol.ClassId()
	t, accessed, toCompanion, canBeValue := typeForQualifier(h, symbol)
	expanded, _ := fullyExpandedClass(h, symbol)
	return ResolvedQualifier{Source: source, Package: id.Package(), RelativeClassName: id.Relative(), Symbol: symbol, ExpandedClass: expanded, TypeArguments: typeArguments,
		ResolvedType: t, AccessedObjectSymbol: accessed, ResolvedToCompanionObject: toCompanion, ExplicitParent: explicitParent, HasExplicitParent: hasParent,
		IsFullyQualified: hasParent, CanBeValue: canBeValue}
}

func packageQualifier(pkg sema.FqName, source sema.Source, explicitParent ExprRef, hasParent bool) ResolvedQualifier {
	return ResolvedQualifier{Source: source, Package: pkg, ResolvedType: ts.Standard().Unit, ExplicitParent: explicitParent, HasExplicitParent: hasParent, IsFullyQualified: hasParent}
}

// resolveRootPartOfQualifier is resolveRootPartOfQualifier: a classifier by name (scopes of the
// tower, innermost first; a visible one wins over invisible ones of inner scopes, and an
// invisible one makes the qualifier carry ConeVisibilityError), else
// continueQualifierInPackage(ROOT, name): a top-level package, or (KT-72173, as K1) a class of
// the root package without import when the access is a receiver.
func resolveRootPartOfQualifier(h Host, name sema.Name, source sema.Source, typeArguments []sema.Projection, isUsedAsReceiver bool) (ResolvedQualifier, inference.CandidateApplicability, bool) {
	ss := h.Session()
	context := h.TowerDataContext()
	var containing []sema.ClassSymbol
	for _, d := range h.ContainingDeclarations() {
		if d.Class != 0 {
			containing = append(containing, d.Class)
		}
	}
	api := apiVersion(h)
	// scope.getUnambiguousCandidate(name) for each scope, innermost first.
	unambiguous := func(candidates []sema.ClassSymbol) (sema.ClassSymbol, inference.CandidateApplicability, bool) {
		var visible, invisible, hidden []sema.ClassSymbol
		for _, c := range candidates {
			list := &invisible
			switch {
			case isClassDeprecatedHidden(c, api) || isAliasOfHiddenObject(h, c, api):
				list = &hidden
			case resolver.IsClassVisible(ss.Resolver, ss.SessionId, h.File(), containing, c):
				list = &visible
			}
			if !slices.Contains(*list, c) {
				*list = append(*list, c)
			}
		}
		best, a := hidden, inference.Hidden
		switch {
		case len(visible) != 0:
			best, a = visible, inference.Resolved
		case len(invisible) != 0:
			best, a = invisible, inference.K2VisibilityError
		}
		best = resolver.FilterOutAmbiguousTypealiases(best)
		if len(best) == 1 {
			return best[0], a, true
		}
		return 0, 0, false
	}
	var scopes [][]sema.ClassSymbol
	for l := range context.LocalScopesInnerFirst() {
		var found []sema.ClassSymbol
		l.ProcessClassifiersByName(name, func(c sema.ClassSymbol) { found = append(found, c) })
		scopes = append(scopes, found)
	}
	for e := range context.NonLocalInnerFirst() {
		var found []sema.ClassSymbol
		switch s := &e.Scope; s.Kind {
		case towerdata.ClassifierScope:
			s.Classifier.ProcessClassifiersByNameWithSubstitution(ss.Resolver, ss.SessionId, name, func(c resolver.ScopeClassifier, _ resolver.ScopeSubstitution) {
				if c.Class != 0 {
					found = append(found, c.Class)
				}
			})
		case towerdata.MemberScope:
			s.Member.ProcessClassifiersByNameWithSubstitution(name, func(c memberscope.ClassifierSymbol, _ *memberscope.Substitutor) {
				if c.Class != 0 {
					found = append(found, c.Class)
				}
			})
		case towerdata.LocalScopeKind:
			s.Local.ProcessClassifiersByName(name, func(c sema.ClassSymbol) { found = append(found, c) })
		}
		scopes = append(scopes, found)
	}
	var firstUnsuccessful sema.ClassSymbol
	var firstApplicability inference.CandidateApplicability
	for _, found := range scopes {
		c, a, ok := unambiguous(found)
		if !ok {
			continue
		}
		if a == inference.Resolved {
			return buildResolvedQualifierForClass(h, c, source, 0, false, typeArguments), inference.Resolved, true
		}
		if firstUnsuccessful == 0 {
			firstUnsuccessful, firstApplicability = c, a
		}
	}
	if firstUnsuccessful != 0 {
		q := buildResolvedQualifierForClass(h, firstUnsuccessful, source, 0, false, typeArguments)
		q.VisibilityError = firstApplicability == inference.K2VisibilityError
		return q, firstApplicability, true
	}
	q, a, ok := continueQualifierInPackage(h, sema.FqRoot, name, source, 0, false, typeArguments)
	if ok && (isUsedAsReceiver || q.Symbol == 0) {
		return q, a, true
	}
	return ResolvedQualifier{}, 0, false
}

// isAliasOfHiddenObject: with SkipHiddenObjectsInResolution, a type alias of a HIDDEN object is
// skipped like the object (kt82555/deprecatedHiddenTypealiasedUsedAsQualifier.kt: the value
// `Obj` is the outer object Obj, not the nested alias of a hidden object).
func isAliasOfHiddenObject(h Host, c sema.ClassSymbol, api ts.LanguageVersion) bool {
	if _, isClass := classKindOf(c); isClass || !h.Session().Supports(ts.SkipHiddenObjectsInResolution) {
		return false
	}
	e, ok := fullyExpandedClass(h, c)
	return ok && isSingleton(e) && isClassDeprecatedHidden(e, api)
}

// continueQualifierInPackage is continueQualifierInPackage(parentFqName, name, ...): the package
// parent.name, else the top-level class parent.name with the type arguments written on this part.
func continueQualifierInPackage(h Host, parent sema.FqName, name sema.Name, source sema.Source, explicitParent ExprRef, hasParent bool, typeArguments []sema.Projection) (ResolvedQualifier, inference.CandidateApplicability, bool) {
	ss := h.Session()
	pkg := parent.Child(name)
	// qualifiedAccess.canBePackagePartOfQualifier(); the annotations of the access are not read.
	canBePackage := len(typeArguments) == 0 || !ss.Supports(ts.ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier)
	if canBePackage && ss.Resolver.HasPackage(ss.SessionId, pkg) {
		return packageQualifier(pkg, source, explicitParent, hasParent), inference.Resolved, true
	}
	c, ok := ss.Resolver.ClassLike(ss.SessionId, sema.TopLevelClassId(parent, name))
	if !ok {
		return ResolvedQualifier{}, 0, false
	}
	return buildResolvedQualifierForClass(h, c, source, explicitParent, hasParent, typeArguments), inference.Resolved, true
}

// continueQualifier is FirResolvedQualifier.continueQualifier(...): a.b where a is a qualifier.
func continueQualifier(h Host, receiver *ResolvedQualifier, receiverExpr ExprRef, name sema.Name, source sema.Source, typeArguments []sema.Projection) (ResolvedQualifier, inference.CandidateApplicability, bool) {
	ss := h.Session()
	class := receiver.ExpandedClass
	if class == 0 {
		class = receiver.Symbol
	}
	if class == 0 {
		return continueQualifierInPackage(h, receiver.Package, name, source, receiverExpr, true, typeArguments)
	}
	nested, ok := resolver.NestedClassifier(ss.Resolver, ss.SessionId, class, name)
	if !ok {
		return ResolvedQualifier{}, 0, false
	}
	// getUnambiguousCandidate: FirTypeCandidateCollector makes a @Deprecated(HIDDEN) classifier a
	// HIDDEN candidate.
	a := inference.Resolved
	if isClassDeprecatedHidden(nested, apiVersion(h)) {
		a = inference.Hidden
	}
	// typeArgumentsForQualifier = qualifiedAccess.typeArguments + extraTypeArguments: the
	// arguments of this part, then those of the outer parts; ConeTypeArgumentsForOuterClass when
	// the continued qualifier has type arguments.
	all := append(slices.Clip(typeArguments), receiver.TypeArguments...)
	q := buildResolvedQualifierForClass(h, nested, source, receiverExpr, true, all)
	q.TypeArgumentsForOuterClass = len(receiver.TypeArguments) != 0
	return q, a, true
}
