package body

// The boundary between the body transformers and call resolution (FirCallResolver,
// FirCallCompleter, FirCallCompletionResultsWriterTransformer), and the calls.Host
// implementation call resolution reads expressions through, via
// crates/kestrel_resolve/src/body/calls_bridge.rs. Every Transformer function here corresponds to
// one upstream entry point called by the transformers; results of call resolution
// (NamedReferences, completion writes) are written into the resolved tree.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// CallState is the call resolution state of a transformer.
type CallState struct {
	// Candidates is the CandidateId storage (id = index + 1).
	Candidates []*calls.Candidate
	// refs are, by expression ref (dense per transformer, Wave 2 W2a: no map lookup per
	// expression), the not yet completed candidate of an expression
	// (FirNamedReferenceWithCandidate) and the FirResolvedQualifier call resolution built.
	refs []refCallState
	// ContainingDeclarations are containingDeclarations for call resolution.
	ContainingDeclarations []calls.ContainingDeclaration
	// errorReferenceDiagnostics are the diagnostics of error candidates rendered again when
	// their body is resolved (rerenderErrorReferenceDiagnostics).
	errorReferenceDiagnostics []pendingErrorReferenceDiagnostic
}

func (s *CallState) candidate(id hir.CandidateId) *calls.Candidate {
	if id == 0 || int(id) > len(s.Candidates) {
		return nil
	}
	return s.Candidates[id-1]
}

func (s *CallState) addCandidate(c *calls.Candidate) hir.CandidateId {
	s.Candidates = append(s.Candidates, c)
	return hir.CandidateId(len(s.Candidates))
}

type refCallState struct {
	candidate *calls.Candidate
	qualifier *calls.ResolvedQualifier
}

func (s *CallState) candidateOf(r dfa.ExprRef) *calls.Candidate {
	if int(r) >= len(s.refs) {
		return nil
	}
	return s.refs[r].candidate
}

// ref is the state of r, grown to hold it.
func (s *CallState) ref(r dfa.ExprRef) *refCallState {
	if int(r) >= len(s.refs) {
		s.refs = append(s.refs, make([]refCallState, int(r)+1-len(s.refs)+len(s.refs)/2)...)
	}
	return &s.refs[r]
}

func (s *CallState) setCandidateOf(r dfa.ExprRef, c *calls.Candidate) { s.ref(r).candidate = c }

func (s *CallState) qualifierOf(r dfa.ExprRef) *calls.ResolvedQualifier {
	if int(r) >= len(s.refs) {
		return nil
	}
	return s.refs[r].qualifier
}

func (s *CallState) setQualifier(r dfa.ExprRef, q *calls.ResolvedQualifier) { s.ref(r).qualifier = q }

// pendingErrorReferenceDiagnostic is a call diagnostic rendered before the arguments of its
// error candidate were completed.
type pendingErrorReferenceDiagnostic struct {
	body          sema.BodyId
	id            hir.ConeDiagnosticId
	diagnostic    *calls.ConeCallDiagnostic
	source        sema.Source
	callSource    sema.Source
	hasCallSource bool
}

func candidateSymbolToResolved(s calls.CandidateSymbol) (hir.ResolvedSymbol, bool) {
	switch s.Kind {
	case calls.SymbolCallable:
		return callableSym(s.Callable), true
	case calls.SymbolClass:
		return classSym(s.Class), true
	case calls.SymbolTypeParameter:
		return hir.ResolvedSymbol{Kind: hir.SymTypeParameter, TypeParam: s.Param}, true
	}
	return hir.ResolvedSymbol{}, false
}

// exprOfRef is the expression of an ExprRef of the current arena.
func (b *Transformer) exprOfRef(r dfa.ExprRef) sema.ExprId {
	body, e := b.DerefXref(r)
	if body != b.BodyId {
		panic(fmt.Sprintf("body: call resolution refers to another arena (%v, current %v)", body, b.BodyId))
	}
	return e
}

func (b *Transformer) renderSymbolsOnNextLines(symbols []calls.CandidateSymbol) string {
	return calls.RenderSymbolsOnNextLines(b.callHost(), symbols)
}

// delegateCallError is the FirDelegatedPropertyChecker diagnostic of a delegate accessor call's
// error (nil: none).
func (b *Transformer) delegateCallError(d *calls.ConeCallDiagnostic) *DelegateCallError {
	switch d.Kind {
	case calls.ConeUnresolvedName, calls.ConeInapplicableWrongReceiver:
		return &DelegateCallError{Kind: DelegateMissing}
	case calls.ConeAmbiguity:
		symbols := make([]calls.CandidateSymbol, len(d.Candidates))
		for i, c := range d.Candidates {
			symbols[i] = c.Symbol()
		}
		rendered := b.renderSymbolsOnNextLines(symbols)
		if d.Applicability.IsSuccess() {
			return &DelegateCallError{Kind: DelegateAmbiguity, Candidates: rendered}
		}
		return &DelegateCallError{Kind: DelegateNoneApplicable, Candidates: rendered}
	case calls.ConeInapplicableCandidate:
		// ConeConstraintSystemHasContradiction if !candidate.isSuccessful: a successful
		// candidate with only hasAdditionalResolutionErrors keeps its own diagnostics.
		if d.Applicability.IsSuccess() && d.Candidate.IsSuccessful() {
			return nil
		}
		return &DelegateCallError{Kind: DelegateNoneApplicable, Candidates: b.renderSymbolsOnNextLines([]calls.CandidateSymbol{d.Candidate.Symbol()})}
	}
	return nil
}

// conventionCallError is the kind of a for loop or componentN call's error for
// FirForLoopChecker and FirDestructuringDeclarationChecker.
func (b *Transformer) conventionCallError(d *calls.ConeCallDiagnostic) *ConventionCallError {
	switch d.Kind {
	case calls.ConeUnresolvedName:
		return &ConventionCallError{Kind: ConvUnresolvedName}
	case calls.ConeHiddenCandidate:
		return &ConventionCallError{Kind: ConvHiddenCandidate}
	case calls.ConeInapplicableWrongReceiver:
		symbols := make([]calls.CandidateSymbol, len(d.Candidates))
		for i, c := range d.Candidates {
			symbols[i] = c.Symbol()
		}
		return &ConventionCallError{Kind: ConvInapplicableWrongReceiver, Candidates: b.renderSymbolsOnNextLines(symbols)}
	case calls.ConeAmbiguity:
		symbols := make([]calls.CandidateSymbol, len(d.Candidates))
		for i, c := range d.Candidates {
			symbols[i] = c.Symbol()
		}
		return &ConventionCallError{Kind: ConvAmbiguity, IsSuccess: d.Applicability.IsSuccess(), Candidates: b.renderSymbolsOnNextLines(symbols)}
	case calls.ConeInapplicableCandidate:
		// candidate.diagnostics.filter { it.applicability == diagnostic.applicability };
		// FirForLoopChecker stops at the first unsafe receiver.
		var problems []InapplicableCandidateProblem
		for _, x := range d.Candidate.Diagnostics() {
			if x.Applicability() != d.Applicability {
				continue
			}
			if x.Kind == calls.DInapplicableUnsafeReceiver {
				problems = append(problems, InapplicableCandidateProblem{UnsafeReceiver: x.ActualType})
				break
			}
			if x.Kind == calls.DOperatorCallOfNonOperatorFunction {
				problems = append(problems, InapplicableCandidateProblem{NonOperator: resolver.DeferredSymbolWithContainingDeclaration(b.Session, resolver.CallableSym(x.Function))})
			}
		}
		return &ConventionCallError{Kind: ConvInapplicableCandidate, Candidate: b.renderSymbolsOnNextLines([]calls.CandidateSymbol{d.Candidate.Symbol()}), Problems: problems,
			SystemHasContradiction: d.Applicability.IsSuccess()}
	case calls.ConeVisibility:
		if s := d.Candidate.Symbol(); s.Kind == calls.SymbolCallable {
			return &ConventionCallError{Kind: ConvVisibility, Args: resolver.InvisibleReferenceArgs(b.R, b.Session, resolver.CallableSym(s.Callable))}
		}
	}
	return &ConventionCallError{Kind: ConvOther}
}

// callCone is the ConeDiagnostic of a call diagnostic on source.
func (b *Transformer) callCone(d *calls.ConeCallDiagnostic, source sema.Source, callSource sema.Source, hasCallSource bool) hir.ConeDiagnosticId {
	// ConeTypeParameterInQualifiedAccess (reported by FirTypeParameterInQualifiedAccessChecker).
	if d.Kind == calls.ConeTypeParameterInQualifiedAccess {
		if s := d.Candidate.Symbol(); s.Kind == calls.SymbolTypeParameter {
			return b.Cone(ConeDiagnostic{Kind: ConeTypeParameterInQualifiedAccessKind, Param: s.Param})
		}
	}
	fir := calls.ToFirDiagnostics(b.callHost(), d, source, callSource, hasCallSource)
	isUnresolvedName := d.IsUnresolvedName()
	var delegate *DelegateCallError
	if IsDelegatedPropertyAccessor(source) {
		delegate = b.delegateCallError(d)
	}
	hasPropertyCandidate := false
	for _, c := range append([]*calls.Candidate{d.Candidate}, d.Candidates...) {
		if c == nil {
			continue
		}
		if sym := c.Symbol(); sym.Kind == calls.SymbolCallable {
			if k := sym.Callable.Kind(); k == sema.CallableProperty || k == sema.CallableSyntheticProperty {
				hasPropertyCandidate = true
			}
		}
	}
	toCall := func(f calls.CallFirDiagnostic) *CallDiagnostic {
		return &CallDiagnostic{Factory: f.Factory, Args: f.Args, Positioning: f.Positioning, Source: f.Source, HasSource: f.HasSource, Severity: f.Severity,
			Repeat: f.Repeat, IsUnresolvedName: isUnresolvedName, HasPropertyCandidate: hasPropertyCandidate, Delegate: delegate}
	}
	if IsConventionCallSource(source) {
		// FirForLoopChecker / FirDestructuringDeclarationChecker report the call's diagnostics
		// (or something else): the kind and all of toFirDiagnostics are kept.
		convention := b.conventionCallError(d)
		var defaults []resolver.Diagnostic
		for _, f := range fir {
			if x, ok := ConeToDiagnostic(b.File.Id, source, &ConeDiagnostic{Kind: ConeCall, Call: toCall(f)}); ok {
				defaults = append(defaults, x)
			}
		}
		var first *CallDiagnostic
		if len(fir) > 0 {
			first = toCall(fir[0])
		} else {
			// No FIR diagnostic of its own (e.g. a suppressed ambiguity): only the kind.
			first = toCall(calls.CallFirDiagnostic{Factory: "OTHER_ERROR", Args: []string{}, Severity: resolver.SeverityError})
		}
		first.Convention, first.DefaultDiagnostics = convention, defaults
		return b.Cone(ConeDiagnostic{Kind: ConeCall, Call: first})
	}
	if len(fir) == 0 {
		// FirDelegatedPropertyChecker reads the reference's diagnostic itself (e.g. an
		// inapplicable setValue whose own diagnostics are not reported).
		if delegate != nil {
			return b.Cone(ConeDiagnostic{Kind: ConeCall, Call: &CallDiagnostic{Args: []string{}, Severity: resolver.SeverityError, IsUnresolvedName: isUnresolvedName, HasPropertyCandidate: hasPropertyCandidate, Delegate: delegate}})
		}
		return b.Cone(ConeDiagnostic{Kind: ConeUnsupportedKind, Reason: "unreported call diagnostic"})
	}
	first := toCall(fir[0])
	// The others are reported by FirDelegatedPropertyChecker instead for delegate accessors.
	if delegate == nil {
		for _, f := range fir[1:] {
			if x, ok := ConeToDiagnostic(b.File.Id, source, &ConeDiagnostic{Kind: ConeCall, Call: toCall(f)}); ok {
				first.ExtraDiagnostics = append(first.ExtraDiagnostics, x)
			}
		}
	}
	return b.Cone(ConeDiagnostic{Kind: ConeCall, Call: first})
}

func projectionRefVariance(k hir.ProjectionKind) sema.Variance {
	switch k {
	case hir.ProjIn:
		return sema.In
	case hir.ProjOut:
		return sema.Out
	}
	return sema.Invariant
}

func (b *Transformer) typeArgumentsOf(id sema.ExprId) []calls.TypeArgument {
	var args []hir.TypeProjectionRef
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		args = k.TypeArguments
	case *hir.Call:
		args = k.TypeArguments
	case *hir.CallableReference:
		args = k.TypeArguments
	}
	out := make([]calls.TypeArgument, len(args))
	for i, a := range args {
		switch a.Kind {
		case hir.ProjStar:
			out[i] = calls.TypeArgument{Kind: calls.TypeArgStar, Source: a.Source}
		case hir.ProjPlaceholder:
			out[i] = calls.TypeArgument{Kind: calls.TypeArgPlaceholder, Source: a.Source}
		default:
			t := b.Arena.TypeRef(a.TypeRef).Ty
			if t == 0 {
				t = unresolvedErrorType("type argument")
			}
			out[i] = calls.TypeArgument{Kind: calls.TypeArgType, Type: t, Variance: projectionRefVariance(a.Kind), Source: a.Source}
		}
	}
	return out
}

// calleeNameSource is the name and source of a raw named callee (false: another reference).
func (b *Transformer) calleeNameSource(id sema.ExprId) (sema.Name, sema.Source, bool) {
	c := b.CalleeOf(id)
	if c == nil || c.Kind != hir.RefNamed {
		return 0, sema.Source{}, false
	}
	return c.Name, c.Source, true
}

// rerenderErrorReferenceDiagnostics renders the ambiguity diagnostics of the error references of
// the current body again, in place, once the body is resolved: kotlinc renders a
// FirErrorReferenceWithCandidate's diagnostic in the checkers, after the arguments of its error
// candidate are completed.
func (b *Transformer) rerenderErrorReferenceDiagnostics() {
	var pending, rest []pendingErrorReferenceDiagnostic
	for _, p := range b.Calls.errorReferenceDiagnostics {
		if p.body == b.BodyId {
			pending = append(pending, p)
		} else {
			rest = append(rest, p)
		}
	}
	b.Calls.errorReferenceDiagnostics = rest
	for _, p := range pending {
		rendered := b.callCone(p.diagnostic, p.source, p.callSource, p.hasCallSource)
		*b.ConeOf(p.id) = *b.ConeOf(rendered)
	}
}

// storeNamedReference writes a NamedReference into the callee of id (and its type).
func (b *Transformer) storeNamedReference(id sema.ExprId, ref calls.NamedReference, callSource sema.Source, hasCallSource bool) {
	b.storeNamedReferenceImpl(id, ref, callSource, hasCallSource, false)
}

// storeNamedReferenceImpl: isLhsOfAssignment (callSite is FirVariableAssignment in
// resolveVariableAccessAndSelectCandidate): a resolved reference's type is approximated to a
// subtype.
func (b *Transformer) storeNamedReferenceImpl(id sema.ExprId, ref calls.NamedReference, callSource sema.Source, hasCallSource, isLhsOfAssignment bool) {
	r := b.Xref(id)
	switch ref.Kind {
	case calls.RefResolved:
		if s, ok := candidateSymbolToResolved(ref.Symbol); ok {
			// isExplicitBackingFieldAccess: buildExplicitBackingFieldReference.
			kind := b.resolvedReferenceKind(ref.Candidate)
			b.SetCallee(id, resolvedNamedRef(ref.Name, s, kind, ref.Source))
			b.writeReceiversOfCandidate(id, ref.Candidate)
			b.recordInvisibleSetter(id, ref.Candidate)
			b.storeTypeFromCallee(id, isLhsOfAssignment)
		} else {
			d := b.Cone(ConeDiagnostic{Kind: ConeUnsupportedKind, Reason: "error symbol"})
			b.SetCallee(id, hir.Reference{Kind: hir.RefConeError, Name: ref.Name, HasName: true, ConeDiagnostic: d, Source: ref.Source})
			b.SetTy(id, unresolvedErrorType("error candidate"))
		}
	case calls.RefWithCandidate:
		c := ref.Candidate
		name := c.CallInfo.Name
		// reference.source: the callee's (a delegated constructor call's super or this reference
		// has the source of its callee expression).
		source := sema.SourceNone
		if callee := b.CalleeOf(id); callee != nil {
			if _, isDelegated := b.Kind(id).(*hir.DelegatedConstructorCall); isDelegated && (callee.Kind == hir.RefSuper || callee.Kind == hir.RefThis) {
				source = callee.Source
			} else if _, s, ok := b.calleeNameSource(id); ok {
				source = s
			}
		}
		cid := b.Calls.addCandidate(c)
		b.Calls.setCandidateOf(r, c)
		b.SetCallee(id, hir.Reference{Kind: hir.RefWithCandidate, Name: name, HasName: true, Candidate: cid, Source: source})
		b.recordInvisibleSetter(id, c)
		b.SetTy(id, calls.InitialTypeOfCandidate(b.callHost(), c))
	case calls.RefError:
		d := b.callCone(ref.Diagnostic, ref.Source, callSource, hasCallSource)
		if _, ok := candidateSymbolToResolved(ref.Candidate.Symbol()); !ok && ref.Diagnostic.Kind == calls.ConeAmbiguity {
			b.Calls.errorReferenceDiagnostics = append(b.Calls.errorReferenceDiagnostics, pendingErrorReferenceDiagnostic{b.BodyId, d, ref.Diagnostic, ref.Source, callSource, hasCallSource})
		}
		// Kept on the diagnostic itself: ids are local to the arena.
		b.ConeOf(d).errorReferenceOriginal = &pendingErrorReferenceDiagnostic{b.BodyId, d, ref.Diagnostic, ref.Source, callSource, hasCallSource}
		cid := b.Calls.addCandidate(ref.Candidate)
		b.Calls.setCandidateOf(r, ref.Candidate)
		b.SetCallee(id, hir.Reference{Kind: hir.RefWithCandidate, Name: ref.Name, HasName: true, Candidate: cid, ConeDiagnostic: d, Source: ref.Source})
		// An inapplicable candidate (e.g. an unsafe call) is checked for its setter too; an
		// invisible one is not (isVisibilityError).
		if ref.Diagnostic.Kind != calls.ConeVisibility {
			b.recordInvisibleSetter(id, ref.Candidate)
		}
		// typeFromCallee: a FirErrorReferenceWithCandidate is a FirNamedReferenceWithCandidate,
		// typed by its candidate.
		b.SetTy(id, calls.InitialTypeOfCandidate(b.callHost(), ref.Candidate))
	}
}

// recordInvisibleSetter marks an access of a property whose setter is not visible here
// (FirReassignmentAndInvisibleSetterChecker.shouldInvisibleSetterBeReported). Every access is
// marked, not only those resolved as the left-hand side of an assignment.
func (b *Transformer) recordInvisibleSetter(id sema.ExprId, c *calls.Candidate) {
	property := c.Symbol().CallableOrZero()
	if property == 0 || !isKind(property, sema.CallableProperty, sema.CallableSyntheticProperty) {
		return
	}
	acc, ok := memberscope.UnwrapFakeOverrides(property).Data().Accessors.Get()
	if !ok || acc.Setter == 0 {
		return
	}
	switch resolver.CallableVisibility(b.R, acc.Setter) {
	case sema.Public, sema.UnknownVisibility, sema.LocalVisibility:
		return
	}
	if calls.IsSetterVisible(b.callHost(), property, c) {
		return
	}
	d := b.Cone(ConeDiagnostic{Kind: ConeInvisibleSetter})
	a := b.AccessMut(id)
	a.NonFatalDiagnostics = append(a.NonFatalDiagnostics, d)
}

// writeReceiversOfCandidate writes the receivers, context arguments and non-fatal diagnostics
// of a candidate resolved without completion (local variables, simple properties).
func (b *Transformer) writeReceiversOfCandidate(id sema.ExprId, c *calls.Candidate) {
	var dispatch, extension sema.ExprId
	if a := c.DispatchReceiver(); a != nil {
		dispatch = b.materializeAtom(a)
	}
	if a := c.ChosenExtensionReceiver(); a != nil {
		extension = b.materializeAtom(a)
	}
	if dispatch != 0 || extension != 0 {
		a := b.AccessMut(id)
		a.DispatchReceiver, a.ExtensionReceiver = dispatch, extension
	}
	// replaceContextArguments(candidate.contextArguments()).
	if args, _ := c.ContextArguments(); len(args) > 0 {
		contextArguments := make([]sema.ExprId, len(args))
		for i, x := range args {
			contextArguments[i] = b.materializeAtom(x)
		}
		b.AccessMut(id).ContextArguments = contextArguments
	}
	if nf := b.nonFatalDiagnosticsOfCandidate(c); len(nf) > 0 {
		a := b.AccessMut(id)
		a.NonFatalDiagnostics = append(a.NonFatalDiagnostics, nf...)
	}
}

// nonFatalDiagnosticsOfCandidate are the nonFatalDiagnostics a resolved candidate adds to its
// access (ConeCallToDeprecatedOverrideOfHidden, NotFunctionAsOperator).
func (b *Transformer) nonFatalDiagnosticsOfCandidate(c *calls.Candidate) []hir.ConeDiagnosticId {
	deprecated := false
	var notFunctionAsOperator hir.ResolvedSymbol
	hasNotFunction := false
	for _, d := range c.Diagnostics() {
		switch d.Kind {
		case calls.DCallToDeprecatedOverrideOfHidden:
			deprecated = true
		case calls.DNotFunctionAsOperator:
			if hasNotFunction {
				continue
			}
			switch d.Symbol.Kind {
			case calls.SymbolCallable:
				notFunctionAsOperator, hasNotFunction = callableSym(d.Symbol.Callable), true
			case calls.SymbolClass:
				notFunctionAsOperator, hasNotFunction = classSym(d.Symbol.Class), true
			}
		}
	}
	var out []hir.ConeDiagnosticId
	if deprecated {
		out = append(out, b.Cone(ConeDiagnostic{Kind: ConeCallToDeprecatedOverrideOfHidden}))
	}
	if hasNotFunction {
		out = append(out, b.Cone(ConeDiagnostic{Kind: ConeNotFunctionAsOperator, Symbol: notFunctionAsOperator}))
	}
	return out
}

func (b *Transformer) materializeAtom(a *calls.Atom) sema.ExprId {
	switch a.Expr.Kind {
	case calls.AtomExprBody:
		return b.exprOfRef(a.Expr.Expr)
	case calls.AtomExprImplicit:
		return b.implicitReceiverExpressionOf(a.Expr.Value)
	}
	return b.Alloc(sema.SourceNone, &hir.Stub{}, a.Expr.Type)
}

func (b *Transformer) materializeReceiver(r *calls.ReceiverWrite) sema.ExprId {
	switch r.Kind {
	case calls.AtomExprBody:
		return b.exprOfRef(r.Expr)
	case calls.AtomExprImplicit:
		return b.implicitReceiverExpressionOf(r.Implicit)
	}
	return b.Alloc(sema.SourceNone, &hir.Stub{}, r.StubType)
}

// ResolveVariableAccessAndSelectCandidate is FirCallResolver.resolveVariableAccessAndSelectCandidate.
func (b *Transformer) ResolveVariableAccessAndSelectCandidate(id sema.ExprId, isUsedAsReceiver, isUsedAsGetClassReceiver bool, mode calls.Mode) sema.ExprId {
	name, source, ok := b.calleeNameSource(id)
	if !ok {
		return id
	}
	// qualifiedAccess.transformExplicitReceiver()
	b.transformExplicitReceiverOf(id)
	r := b.Xref(id)
	var explicitReceiver *calls.ExplicitReceiver
	if e := b.ExplicitReceiverOf(id); e != 0 {
		explicitReceiver = &calls.ExplicitReceiver{Expr: b.Xref(e)}
	}
	callSite := calls.CallSite{Kind: calls.SitePropertyAccess, Expr: r}
	if mode.Kind == calls.ModeAssignmentLValue {
		callSite.Kind = calls.SiteVariableAssignment
	}
	in := calls.CallInfoInit{CallSite: callSite, CallKind: calls.KindVariableAccess, Name: name, ExplicitReceiver: explicitReceiver,
		TypeArguments: b.typeArgumentsOf(id), ResolutionMode: mode, Origin: hir.OriginRegular, IsUsedAsGetClassReceiver: isUsedAsGetClassReceiver}
	res := calls.ResolveVariableAccessAndSelectCandidate(b.callHost(), in, source, isUsedAsReceiver)
	switch res.Kind {
	case calls.AccessQualifier:
		// buildResolvedQualifierResult(sourceElement = qualifiedAccess.source): a.b as a whole.
		q := res.Qualifier
		q.Source = b.E(id).Source
		var written []hir.TypeProjectionRef
		if k, ok := b.Kind(id).(*hir.QualifiedAccess); ok {
			written = k.TypeArguments
		}
		e := b.exprOfRef(b.buildResolvedQualifier(q))
		if node, ok := b.Kind(e).(*hir.ResolvedQualifierExpr); ok {
			node.Q.TypeArgumentRefs = written
		}
		return e
	case calls.AccessReifiedTypeParameter:
		t := sema.TypeParameterType(res.TypeParameter, false)
		return b.Alloc(b.E(id).Source, &hir.ResolvedReifiedParameterReference{Param: res.TypeParameter}, t)
	}
	b.storeNamedReferenceImpl(id, res.Reference, sema.Source{}, false, mode.Kind == calls.ModeAssignmentLValue)
	return id
}

func (b *Transformer) callArguments(id sema.ExprId) []calls.CallArgument {
	args, _ := b.RawArgumentsOf(id)
	out := make([]calls.CallArgument, len(args))
	for i, a := range args {
		out[i] = calls.CallArgument{Expr: b.Xref(a.Expr), Kind: a.Kind, ArgName: a.Name, Source: a.Source}
	}
	return out
}

// ResolveCallAndSelectCandidate is FirCallResolver.resolveCallAndSelectCandidate.
func (b *Transformer) ResolveCallAndSelectCandidate(id sema.ExprId, mode calls.Mode) sema.ExprId {
	r := b.Xref(id)
	var name sema.Name
	var source sema.Source
	if k, ok := b.Kind(id).(*hir.ComponentCall); ok && k.Callee.Kind == hir.RefNamed {
		name, source = k.Callee.Name, k.Callee.Source
	} else {
		n, s, ok := b.calleeNameSource(id)
		if !ok {
			return id
		}
		name, source = n, s
	}
	origin, isImplicitInvoke, isCallWithExplicitReceiver := hir.OriginRegular, false, false
	switch k := b.Kind(id).(type) {
	case *hir.Call:
		origin, isImplicitInvoke, isCallWithExplicitReceiver = k.Origin, k.IsImplicitInvoke, k.IsCallWithExplicitReceiver
	case *hir.ComponentCall:
		// FirComponentCall.origin is FirFunctionCallOrigin.Operator.
		origin = hir.OriginOperator
	}
	var explicitReceiver *calls.ExplicitReceiver
	if e := b.ExplicitReceiverOf(id); e != 0 {
		explicitReceiver = &calls.ExplicitReceiver{Expr: b.Xref(e)}
	}
	invokeMode := calls.InvokeNone
	if isImplicitInvoke {
		invokeMode = calls.InvokeRegular
	}
	in := calls.CallInfoInit{
		CallSite: calls.CallSite{Kind: calls.SiteFunctionCall, Expr: r, Origin: origin, IsImplicitInvoke: isImplicitInvoke, IsCallWithExplicitReceiver: isCallWithExplicitReceiver, CalleeName: name},
		CallKind: calls.KindFunction, Name: name, ExplicitReceiver: explicitReceiver, Arguments: b.callArguments(id), TypeArguments: b.typeArgumentsOf(id),
		ResolutionMode: mode, Origin: origin, ImplicitInvokeMode: invokeMode,
	}
	callSource := b.E(id).Source
	result := calls.ResolveCallAndSelectCandidate(b.callHost(), in, source)
	if perfcount.On {
		b.lastNumCandidates = result.NumCandidates
	}
	if info := result.ImplicitInvoke; info != nil {
		// f(args) resolved to f.invoke(args).
		if er := info.ExplicitReceiver; er != nil && !er.IsStub {
			b.SetExplicitReceiver(id, b.exprOfRef(er.Expr))
		}
		if k, ok := b.Kind(id).(*hir.Call); ok {
			k.IsImplicitInvoke = true
		}
	}
	b.storeNamedReference(id, result.Reference, callSource, true)
	return id
}

// CompleteCall is FirCallCompleter.completeCall.
func (b *Transformer) CompleteCall(id sema.ExprId, mode calls.Mode, skipEvenPartialCompletion bool) sema.ExprId {
	r := b.Xref(id)
	candidate := b.Calls.candidateOf(r)
	if candidate == nil || skipEvenPartialCompletion {
		return id
	}
	if _, ok := b.Kind(id).(*hir.Call); ok {
		b.replaceLambdaArgumentEffects(id, candidate)
	}
	result := calls.CompleteCall(b.callHost(), r, candidate, &mode)
	if len(result.Writes) == 0 {
		// FirCallCompleter writes initialType even for an unsuccessful candidate.
		b.SetTy(id, result.ResultType)
		return id
	}
	if int(r) < len(b.Calls.refs) {
		b.Calls.refs[r].candidate = nil
	}
	var synthetic []sema.ExprId
	written := map[sema.ExprId]struct{}{}
	for _, w := range result.Writes {
		// The results are written to the completed expression: the candidate of an implicit
		// invoke receiver shares the call site of the invoke call but belongs to the receiver
		// access built for it.
		if w.Kind == calls.WriteCall && w.Call.Candidate == candidate {
			c := *w.Call
			c.Expr = r
			w.Call, w.Expr = &c, r
		}
		if w.Kind == calls.WriteCall {
			e := b.exprOfRef(w.Call.Expr)
			written[e] = struct{}{}
			if b.IsSyntheticCall(e) {
				synthetic = append(synthetic, e)
			}
		}
		b.applyCompletionWrite(w)
	}
	b.writeSafeCallTypes(id, written)
	// Blocks of synthetic calls get their type after the calls they end with are written.
	for i := len(synthetic) - 1; i >= 0; i-- {
		b.writeResultTypesOfSyntheticCallBlocks(synthetic[i])
	}
	return id
}

func writeExpr(w *calls.CompletionWrite) dfa.ExprRef {
	switch w.Kind {
	case calls.WriteCall:
		return w.Call.Expr
	case calls.WriteLambda:
		return w.Lambda.Expr
	case calls.WriteCallableReference:
		return w.CallableReference.Expr
	}
	return w.Expr
}

func (b *Transformer) applyCompletionWrite(w calls.CompletionWrite) {
	if body, _ := b.DerefXref(writeExpr(&w)); body != b.BodyId {
		if b.DeferredPublication == nil {
			panic("body: completion writes require a private arena")
		}
		bodies := *b.DeferredPublication
		i := -1
		for j, x := range bodies {
			if x.Body == body {
				i = j
				break
			}
		}
		if i < 0 {
			panic("body: live completion write arena")
		}
		rb := bodies[i]
		*b.DeferredPublication = append(bodies[:i:i], bodies[i+1:]...)
		b.WithResolvedBodyAsCurrent(rb, func() { b.applyCompletionWrite(w) })
		d := *b.DeferredPublication
		d = append(d, nil)
		copy(d[i+1:], d[i:])
		d[i] = rb
		*b.DeferredPublication = d
		return
	}
	switch w.Kind {
	case calls.WriteCall:
		b.applyCallWrite(w.Call)
	case calls.WriteLambda:
		l := w.Lambda
		e := b.exprOfRef(l.Expr)
		b.SetTy(e, l.FunctionType)
		if k, ok := b.Kind(e).(*hir.AnonymousFunctionExpr); ok {
			if s := b.LocalSymbol(k.Decl); s.Kind == LocalCallable {
				s.Callable.Data().ReturnType.Set(l.ReturnType)
			}
			if af, ok := b.Arena.Decl(k.Decl).Kind.(*hir.AnonymousFunctionDecl); ok {
				b.Arena.TypeRef(af.ReturnType).Ty = l.ReturnType
				if af.Resolved == nil {
					af.Resolved = &hir.ResolvedAnonymousFunction{InlineStatus: hir.InlineStatusUnknown}
				}
				af.Resolved.FunctionType = l.FunctionType
				af.Resolved.AnalyzedReturnType = b.LambdaAnalyzedReturnTypes[declInBody{b.BodyId, k.Decl}]
			}
		}
	case calls.WriteCallableReference:
		c := w.CallableReference
		e := b.exprOfRef(c.Expr)
		b.SetTy(e, c.ResolvedType)
		if k, ok := b.Kind(e).(*hir.CallableReference); ok && c.Call != nil && k.ExplicitReceiver != 0 {
			receiver := &calls.ExplicitReceiver{Expr: b.Xref(k.ExplicitReceiver)}
			if q, _, ok := calls.QualifierReceiver(b.callHost(), receiver); ok && !calls.IsUsedAsExpressionReceiverIn(b.callHost(), q, c.Call.Candidate) {
				b.markQualifierNotUsedAsExpression(q)
			}
		}
		if c.Call != nil {
			b.applyCallWrite(c.Call)
		} else if ref := c.Reference; ref != nil && ref.Kind == calls.RefError {
			// FirErrorReferenceWithCandidate.toErrorReference: the reference keeps its diagnostic.
			d := b.callCone(ref.Diagnostic, ref.Source, sema.Source{}, false)
			b.SetCallee(e, hir.Reference{Kind: hir.RefConeError, Name: ref.Name, HasName: true, ConeDiagnostic: d, Source: ref.Source})
		}
	case calls.WriteExpressionType:
		e := b.exprOfRef(w.Expr)
		b.SetTy(e, w.Type)
		if _, ok := b.Kind(e).(*hir.Literal); ok {
			b.approximateIntegerLiteralAndOperator(e, w.Type)
		}
	case calls.WriteSubstituteAfterPCLA:
		// FirTypeVariablesAfterPCLATransformer: final types of the lambda's expressions and of the
		// declarations local to it.
		root := b.exprOfRef(w.Expr)
		var nodes []sema.ExprId
		var declarations []sema.DeclId
		WalkWithDeclarations(&b.Arena, root, func(x sema.ExprId) { nodes = append(nodes, x) }, func(d sema.DeclId) { declarations = append(declarations, d) })
		for _, x := range nodes {
			if t := b.Ty(x); t != 0 {
				b.SetTy(x, ts.SubstituteOrSelf(w.Substitutor, b.TC, t))
			}
		}
		for _, d := range declarations {
			var typeRef sema.TypeRefId
			switch k := b.Arena.Decl(d).Kind.(type) {
			case *hir.PropertyDecl:
				typeRef = k.ReturnType
			case *hir.FunctionDecl:
				typeRef = k.ReturnType
			case *hir.AnonymousFunctionDecl:
				typeRef = k.ReturnType
			case *hir.AccessorDecl:
				typeRef = k.ReturnType
			case *hir.ValueParameterDecl:
				typeRef = k.TypeRef
			}
			if typeRef != 0 {
				if t := b.Arena.TypeRef(typeRef).Ty; t != 0 {
					b.Arena.TypeRef(typeRef).Ty = ts.SubstituteOrSelf(w.Substitutor, b.TC, t)
				}
			}
			if s := b.LocalSymbol(d); s.Kind == LocalCallable {
				if t, ok := s.Callable.Data().ReturnType.Get(); ok {
					if n := ts.SubstituteOrSelf(w.Substitutor, b.TC, t); n != t {
						s.Callable.Data().ReturnType.ReplaceAfterPCLA(n)
					}
				}
			}
		}
	}
}

func (b *Transformer) applyCallWrite(c *calls.ResolvedCallWrite) {
	e := b.exprOfRef(c.Expr)
	if b.IsSyntheticCall(e) {
		b.applySyntheticCallWrite(e, c)
		return
	}
	// A call inside a PCLA lambda is written again when the builder call is completed: its
	// callee may already be the error reference of the first writing.
	callee := b.CalleeOf(e)
	name, source := c.Candidate.CallInfo.Name, sema.SourceNone
	var previousError hir.ConeDiagnosticId
	isErrorWithoutCandidate := false
	if callee != nil {
		switch callee.Kind {
		case hir.RefWithCandidate, hir.RefNamed, hir.RefResolvedNamed, hir.RefConeError:
			name, source = callee.Name, callee.Source
		case hir.RefResolvedError:
			name, source = callee.ResolvedError.Name, callee.ResolvedError.Source
		}
		if callee.Kind == hir.RefWithCandidate {
			previousError = callee.ConeDiagnostic
		}
		// calleeReference as? FirNamedReferenceWithCandidate ?: return: an error reference
		// without candidate is not written.
		isErrorWithoutCandidate = callee.Kind == hir.RefConeError
	}
	written := b.resolvedCalleeOfWrite(e, name, source, previousError, c.Candidate, c.Callee)
	if callee != nil && !isErrorWithoutCandidate {
		b.SetCallee(e, written)
	}
	b.writeCallResults(e, c)
}

// resolvedReferenceKind is isExplicitBackingFieldAccess: buildExplicitBackingFieldReference or a
// plain resolved reference.
func (b *Transformer) resolvedReferenceKind(c *calls.Candidate) hir.ResolvedReferenceKind {
	p := c.Symbol().CallableOrZero()
	if p == 0 {
		return hir.ResolvedReferenceKind{}
	}
	field := calls.ExplicitBackingField(b.callHost(), p)
	if field == 0 {
		return hir.ResolvedReferenceKind{}
	}
	if c.HasVisibleBackingField {
		// processBackingFieldAccess reads the field's type: a field of a local class member
		// declared further down is resolved first.
		b.jumpToLocalClassMemberOwning(field, memberscope.OriginalOrSelf(p))
	}
	return hir.ResolvedReferenceKind{Kind: hir.RefPropertyWithExplicitBackingField, HasVisibleBackingField: c.HasVisibleBackingField}
}

// resolvedCalleeOfWrite is FirNamedReferenceWithCandidate.toResolvedReference() of a written
// call.
func (b *Transformer) resolvedCalleeOfWrite(e sema.ExprId, name sema.Name, source sema.Source, previousError hir.ConeDiagnosticId, c *calls.Candidate, callee calls.CalleeWrite) hir.Reference {
	symbol, ok := candidateSymbolToResolved(callee.Symbol)
	if callee.Diagnostic == nil {
		switch {
		case ok && previousError != 0:
			// FirErrorReferenceWithCandidate.toResolvedReference() keeps the diagnostic.
			return hir.Reference{Kind: hir.RefResolvedError, Name: name, HasName: true, Source: source,
				ResolvedError: &hir.ResolvedErrorReference{Name: name, Symbol: symbol, Diagnostic: previousError, Source: source}}
		case ok:
			return resolvedNamedRef(name, symbol, b.resolvedReferenceKind(c), source)
		case previousError != 0:
			return hir.Reference{Kind: hir.RefConeError, Name: name, HasName: true, ConeDiagnostic: previousError, Source: source}
		}
		d := b.Cone(ConeDiagnostic{Kind: ConeUnsupportedKind, Reason: "error symbol"})
		return hir.Reference{Kind: hir.RefConeError, Name: name, HasName: true, ConeDiagnostic: d, Source: source}
	}
	// The reference to an error candidate keeps its diagnostic (toResolvedReference of a
	// FirErrorReferenceWithCandidate). kotlinc renders it from the candidate as completion left
	// it, which the diagnostic of the write is; a ConeFunctionCallExpectedError keeps its kind
	// around it (FUNCTION_CALL_EXPECTED, then the candidate's own diagnostics).
	d := previousError
	var orig *pendingErrorReferenceDiagnostic
	if previousError != 0 {
		orig = b.ConeOf(previousError).errorReferenceOriginal
	}
	if orig != nil && ok && orig.diagnostic.Kind == calls.ConeFunctionCallExpected {
		wrapped := *orig.diagnostic
		wrapped.Original = callee.Diagnostic
		d = b.callCone(&wrapped, orig.source, orig.callSource, orig.hasCallSource)
	} else if d == 0 || ok {
		d = b.callCone(callee.Diagnostic, source, b.E(e).Source, true)
	}
	if ok {
		return hir.Reference{Kind: hir.RefResolvedError, Name: name, HasName: true, Source: source,
			ResolvedError: &hir.ResolvedErrorReference{Name: name, Symbol: symbol, Diagnostic: d, Source: source}}
	}
	return hir.Reference{Kind: hir.RefConeError, Name: name, HasName: true, ConeDiagnostic: d, Source: source}
}

// writeCallResults writes the type, receivers and argument mapping of a written call.
func (b *Transformer) writeCallResults(e sema.ExprId, c *calls.ResolvedCallWrite) {
	b.SetTy(e, c.ResultType)
	var dispatch, extension sema.ExprId
	if c.DispatchReceiver != nil {
		dispatch = b.materializeReceiver(c.DispatchReceiver)
	}
	if c.ExtensionReceiver != nil {
		extension = b.materializeReceiver(c.ExtensionReceiver)
	}
	contextArguments := make([]sema.ExprId, len(c.ContextArguments))
	for i := range c.ContextArguments {
		contextArguments[i] = b.materializeReceiver(&c.ContextArguments[i])
	}
	raw, _ := b.RawArgumentsOf(e)
	hasRawArguments := len(raw) > 0
	// Function calls (FirComponentCall is one) have an argument mapping, possibly empty.
	isCallKind := false
	switch b.Kind(e).(type) {
	case *hir.Call, *hir.ComponentCall, *hir.DelegatedConstructorCall:
		isCallKind = true
	}
	hasMapping := !(len(c.ArgumentMapping) == 0 && (hasRawArguments || !isCallKind))
	var mapping []hir.MappedArgument
	if hasMapping {
		mapping = make([]hir.MappedArgument, len(c.ArgumentMapping))
		for i, m := range c.ArgumentMapping {
			mapping[i] = hir.MappedArgument{Expr: b.exprOfRef(m.Expr), Parameter: m.Param.Index}
		}
	}
	for _, at := range c.ArgumentExpectedTypes {
		ae := b.exprOfRef(at.Expr)
		if b.isIntegerLiteralOrOperatorCall(ae) {
			b.approximateIntegerLiteralAndOperator(ae, at.Type)
		}
	}
	// annotationCall.replaceArgumentMapping(argumentList.toAnnotationArgumentMapping()).
	if ac, ok := b.Kind(e).(*hir.AnnotationCall); ok && ac.Resolved != nil {
		if constructor := c.Candidate.Symbol().CallableOrZero(); constructor != 0 {
			sig := calls.SignatureOfCallable(constructor)
			m := make([]hir.NamedArgumentExpr, len(c.ArgumentMapping))
			for i, x := range c.ArgumentMapping {
				m[i] = hir.NamedArgumentExpr{Name: x.Param.Get(sig).Name, Expr: b.exprOfRef(x.Expr)}
			}
			ac.Resolved.ArgumentMapping = m
		}
	}
	if b.accessSlot(e) != nil {
		// nonFatalDiagnostics of the candidate (FirCallCompletionResultsWriterTransformer).
		nf := b.nonFatalDiagnosticsOfCandidate(c.Candidate)
		// The invisible setter recorded when the reference was stored is kept.
		if prev := *b.accessSlot(e); prev != nil {
			for _, d := range prev.NonFatalDiagnostics {
				if b.ConeOf(d).Kind == ConeInvisibleSetter {
					nf = append(nf, d)
				}
			}
		}
		typeArguments := make([]sema.Projection, len(c.TypeArguments))
		for i, t := range c.TypeArguments {
			typeArguments[i] = sema.InvariantOf(t)
		}
		*b.accessSlot(e) = &hir.ResolvedAccess{DispatchReceiver: dispatch, ExtensionReceiver: extension, ContextArguments: contextArguments,
			TypeArguments: typeArguments, HasArgumentMapping: hasMapping, ArgumentMapping: mapping, NonFatalDiagnostics: nf}
	}
}

// HasCandidate is calleeReference is FirNamedReferenceWithCandidate.
func (b *Transformer) HasCandidate(id sema.ExprId) bool {
	c := b.CalleeOf(id)
	return c != nil && c.Kind == hir.RefWithCandidate
}

// candidateSymbol is candidate()?.symbol of a not yet completed access (0: none).
func (b *Transformer) candidateSymbol(id sema.ExprId) sema.CallableSymbol {
	if c := b.Calls.candidateOf(b.Xref(id)); c != nil {
		return c.Symbol().CallableOrZero()
	}
	return 0
}

// CandidateIsSuccessful is (calleeReference as? FirNamedReferenceWithCandidate)?.isError == false
// (false, false: not a reference with candidate).
func (b *Transformer) CandidateIsSuccessful(id sema.ExprId) (bool, bool) {
	c := b.CalleeOf(id)
	if c == nil || c.Kind != hir.RefWithCandidate {
		return false, false
	}
	return c.ConeDiagnostic == 0, true
}

// CandidateIsUnresolvedName is diagnostic is ConeUnresolvedNameError of an error reference with
// candidate.
func (b *Transformer) CandidateIsUnresolvedName(id sema.ExprId) bool {
	c := b.CalleeOf(id)
	if c == nil || c.Kind != hir.RefWithCandidate || c.ConeDiagnostic == 0 {
		return false
	}
	d := b.ConeOf(c.ConeDiagnostic)
	return d.Kind == ConeCall && d.Call.Factory == "UNRESOLVED_REFERENCE"
}

// CandidateReturnTypeIsSubtypeOf is operatorReturnTypeMatches of transformAugmentedAssignment.
func (b *Transformer) CandidateReturnTypeIsSubtypeOf(id sema.ExprId, t sema.TypeId) bool {
	c := b.Calls.candidateOf(b.Xref(id))
	if c == nil {
		return false
	}
	ty := calls.InitialTypeOfCandidate(b.callHost(), c)
	substituted := ts.SubstituteOrSelf(c.System().BuildCurrentSubstitutor(), b.TC, ty)
	return ts.IsSubtypeOfCtx(b.TC, substituted, t, true)
}
