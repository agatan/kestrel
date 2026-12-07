package body

// Port of FirSyntheticCallGenerator.kt and of the synthetic-call part of
// FirCallCompletionResultsWriterTransformer.kt (transformSyntheticCall) from the Kotlin project
// (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
// License 2.0). Modified: translated to Go.
//
// when, try, ?:, !! and == (with a non-proper right-hand side) are resolved as calls of
// synthetic generic functions (fun <K> WHEN_CALL(vararg branches: K): K, ...), so the types of
// their branches are inferred together, and together with an outer call when the expression is
// one of its arguments. HIR has no callee on these expressions: the callee reference of a
// synthetic call lives in ResolvedBody.SyntheticCallees.
//
// Callable references outside call arguments are resolved as the argument of a fake call of
// fun ACCEPT_SPECIFIC_TYPE_CALL(reference: <expected type or Any>): Unit; the fake call is an
// unreachable Call node of the arena.

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// SyntheticCallableId names.
const (
	SyntheticWhen               = "WHEN_CALL"
	SyntheticTry                = "TRY_CALL"
	SyntheticCheckNotNull       = "CHECK_NOT_NULL_CALL"
	SyntheticElvis              = "ELVIS_CALL"
	SyntheticEquality           = "EQUALITY_CALL"
	SyntheticId                 = "ID_CALL"
	SyntheticAcceptSpecificType = "ACCEPT_SPECIFIC_TYPE_CALL"
)

var syntheticPackage = sema.ParseFqName("_synthetic")

// memberFunction is generateMemberFunction: a public final synthetic function.
func memberFunction(session sema.SessionId, name string, typeParameters []sema.TypeParamId, valueParameters []sema.ValueParam, returnType sema.TypeId) sema.CallableSymbol {
	id := sema.CallableId{Package: syntheticPackage, Name: sema.Identifier(name)}
	s := sema.AllocCallable(sema.CallableFunction, id, sema.Origin{Kind: sema.OriginSynthetic, Session: session, Synthetic: sema.SynFakeFunction}, func(d *sema.CallableData) {
		d.TypeParameters = typeParameters
		d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Final})
		d.ReturnType.Set(returnType)
		d.Signature.Set(&sema.Signature{ValueParameters: valueParameters})
		d.Annotations.Set(nil)
	})
	for _, p := range typeParameters {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: s})
	}
	return s
}

func valueParameter(name string, t, varargElement sema.TypeId) sema.ValueParam {
	return sema.ValueParam{Name: sema.Identifier(name), Type: t, VarargElement: varargElement}
}

// selectTypeParameter is generateSyntheticSelectTypeParameter: K with the default bound Any?.
func selectTypeParameter() sema.TypeParamId {
	p := sema.AllocTypeParam(sema.Identifier("K"), sema.Invariant, false)
	p.Data().Bounds.Set([]sema.TypeId{ts.Standard().NullableAny})
	p.Data().Annotations.Set(nil)
	return p
}

// selectFunction is generateSyntheticSelectFunction: fun <K> select(vararg branches: K): K.
func selectFunction(session sema.SessionId, name string) sema.CallableSymbol {
	k := selectTypeParameter()
	kt := sema.TypeParameterType(k, false)
	array := sema.ClassType(sema.StandardClassIDs().Array, []sema.Projection{sema.InvariantOf(kt)}, false)
	return memberFunction(session, name, []sema.TypeParamId{k}, []sema.ValueParam{valueParameter("branches", array, kt)}, kt)
}

// SyntheticFunctions are the synthetic functions of a use-site session (FirSyntheticCallGenerator's
// fields).
type SyntheticFunctions struct {
	WhenSelect, TrySelect, Id, CheckNotNull, Elvis, Equality sema.CallableSymbol
}

func newSyntheticFunctions(session sema.SessionId) *SyntheticFunctions {
	// fun <K> checkNotNull(arg: K?): K & Any
	k := selectTypeParameter()
	checkNotNull := memberFunction(session, SyntheticCheckNotNull, []sema.TypeParamId{k},
		[]sema.ValueParam{valueParameter("arg", sema.TypeParameterType(k, true), 0)}, sema.DefinitelyNotNullType(sema.TypeParameterType(k, false)))
	// fun <K> elvis(x: K?, y: K): @Exact K
	k2 := selectTypeParameter()
	k2t := sema.TypeParameterType(k2, false)
	exact := k2t.WithAttrs(&sema.Attrs{Flags: sema.AttrExact})
	elvis := memberFunction(session, SyntheticElvis, []sema.TypeParamId{k2},
		[]sema.ValueParam{valueParameter("x", sema.TypeParameterType(k2, true), 0), valueParameter("y", k2t, 0)}, exact)
	// fun equals(x: Any?, y: Any?): Boolean
	st := ts.Standard()
	equality := memberFunction(session, SyntheticEquality, nil, []sema.ValueParam{valueParameter("x", st.NullableAny, 0), valueParameter("y", st.NullableAny, 0)}, st.Boolean)
	return &SyntheticFunctions{
		WhenSelect:   selectFunction(session, SyntheticWhen),
		TrySelect:    selectFunction(session, SyntheticTry),
		Id:           selectFunction(session, SyntheticId),
		CheckNotNull: checkNotNull,
		Elvis:        elvis,
		Equality:     equality,
	}
}

func (b *Transformer) syntheticFunctions() *SyntheticFunctions { return b.Phase.Synthetic(b.Session) }

// generateCalleeReferenceWithCandidate is generateCallInfo + generateCandidate + processCandidate.
func (b *Transformer) generateCalleeReferenceWithCandidate(callSite sema.ExprId, function sema.CallableSymbol, arguments []sema.ExprId, callKind calls.CallKind, mode calls.Mode) calls.NamedReference {
	name := function.Data().Id.Name
	args := make([]calls.CallArgument, len(arguments))
	for i, a := range arguments {
		args[i] = calls.CallArgument{Expr: b.Xref(a), Kind: hir.ArgPositional, Source: b.E(a).Source}
	}
	h := b.callHost()
	info := calls.NewCallInfo(h, calls.CallInfoInit{CallSite: calls.CallSite{Kind: calls.SiteSynthetic, Expr: b.Xref(callSite)}, CallKind: callKind, Name: name,
		Arguments: args, ResolutionMode: mode, Origin: hir.OriginRegular})
	factory := calls.NewCandidateFactory(h, info)
	candidate := factory.CreateCandidate(h, info, calls.CallableCandidate(function), calls.NoExplicitReceiver, calls.OriginScope{}, nil, nil, false, false)
	applicability := calls.ProcessCandidate(h, candidate, true, false)
	if !candidate.IsSuccessful() {
		return calls.NamedReference{Kind: calls.RefError, Name: name, Candidate: candidate, Source: b.E(callSite).Source,
			Diagnostic: &calls.ConeCallDiagnostic{Kind: calls.ConeInapplicableCandidate, Applicability: applicability, Candidate: candidate}}
	}
	return calls.NamedReference{Kind: calls.RefWithCandidate, Candidate: candidate}
}

// storeSyntheticReference is transformCalleeReference(UpdateReference, reference) of a
// synthetic call.
func (b *Transformer) storeSyntheticReference(id sema.ExprId, reference calls.NamedReference) {
	r := b.Xref(id)
	source := b.E(id).Source
	var name sema.Name
	var errorId hir.ConeDiagnosticId
	switch reference.Kind {
	case calls.RefWithCandidate:
		name = reference.Candidate.CallInfo.Name
	case calls.RefError:
		name = reference.Name
		errorId = b.callCone(reference.Diagnostic, reference.Source, source, true)
	default:
		panic("body: synthetic calls are resolved with a candidate")
	}
	cid := b.Calls.addCandidate(reference.Candidate)
	b.Calls.setCandidateOf(r, reference.Candidate)
	b.SyntheticCallees[id] = hir.Reference{Kind: hir.RefWithCandidate, Name: name, HasName: true, Candidate: cid, ConeDiagnostic: errorId, Source: source}
}

func (b *Transformer) generateSyntheticSelectCallee(id sema.ExprId, function sema.CallableSymbol, arguments []sema.ExprId, mode calls.Mode) {
	b.storeSyntheticReference(id, b.generateCalleeReferenceWithCandidate(id, function, arguments, calls.KindSyntheticSelect, mode))
}

// GenerateSyntheticArrayOfCall is generateSyntheticArrayOfCall: the callee of an array literal,
// the arrayOf function of the expected type (calculateArrayOfSymbol: toArrayOfFactoryName with
// eagerlyReturnNonPrimitive, so arrayOf for an expected type that is no array). Without that
// function in the session the literal gets an error type (ConeUnresolvedNameError).
func (b *Transformer) GenerateSyntheticArrayOfCall(id sema.ExprId, arguments []sema.ExprId, expected sema.TypeId, mode calls.Mode) {
	ids := sema.StandardClassIDs()
	class := b.FullyExpandedType(expected).LowerBoundIfFlexible().ClassId()
	name := sema.NewName("arrayOf")
	if class != 0 {
		found := false
		for _, m := range []map[sema.ClassId]sema.ClassId{ids.PrimitiveArrayTypeByElementType, ids.UnsignedArrayTypeByElementType} {
			for e, a := range m {
				if a == class {
					// intArrayOf, ..., ubyteArrayOf, ...
					name = sema.NewName(strings.ToLower(e.ShortName().String()) + "ArrayOf")
					found = true
					break
				}
			}
			if found {
				break
			}
		}
	}
	var function sema.CallableSymbol
	for _, c := range b.R.TopLevelCallables(nil, b.Session, sema.ParseFqName("kotlin"), name) {
		if c.Kind() == sema.CallableFunction {
			function = c
			break
		}
	}
	if function == 0 {
		b.SetTy(id, sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "unresolved arrayOf"}))
		return
	}
	b.storeSyntheticReference(id, b.generateCalleeReferenceWithCandidate(id, function, arguments, calls.KindFunction, mode))
}

// GenerateCalleeForWhenExpression is generateCalleeForWhenExpression.
func (b *Transformer) GenerateCalleeForWhenExpression(id sema.ExprId, mode calls.Mode) {
	k := b.Kind(id).(*hir.When)
	arguments := make([]sema.ExprId, len(k.Branches))
	for i, br := range k.Branches {
		arguments[i] = br.Result
	}
	b.generateSyntheticSelectCallee(id, b.syntheticFunctions().WhenSelect, arguments, mode)
}

func tryArguments(k *hir.Try) []sema.ExprId {
	arguments := make([]sema.ExprId, 0, 1+len(k.Catches))
	arguments = append(arguments, k.Block)
	for _, c := range k.Catches {
		arguments = append(arguments, c.Block)
	}
	return arguments
}

// GenerateCalleeForTryExpression is generateCalleeForTryExpression.
func (b *Transformer) GenerateCalleeForTryExpression(id sema.ExprId, mode calls.Mode) {
	b.generateSyntheticSelectCallee(id, b.syntheticFunctions().TrySelect, tryArguments(b.Kind(id).(*hir.Try)), mode)
}

// GenerateCalleeForCheckNotNullCall is generateCalleeForCheckNotNullCall.
func (b *Transformer) GenerateCalleeForCheckNotNullCall(id sema.ExprId, mode calls.Mode) {
	k := b.Kind(id).(*hir.CheckNotNull)
	b.generateSyntheticSelectCallee(id, b.syntheticFunctions().CheckNotNull, []sema.ExprId{k.Argument}, mode)
}

// GenerateCalleeForElvisExpression is generateCalleeForElvisExpression.
func (b *Transformer) GenerateCalleeForElvisExpression(id sema.ExprId, mode calls.Mode) {
	k := b.Kind(id).(*hir.Elvis)
	b.generateSyntheticSelectCallee(id, b.syntheticFunctions().Elvis, []sema.ExprId{k.Lhs, k.Rhs}, mode)
}

// GenerateCalleeForEqualityOperatorCall is generateCalleeForEqualityOperatorCall.
func (b *Transformer) GenerateCalleeForEqualityOperatorCall(id sema.ExprId, mode calls.Mode) {
	k := b.Kind(id).(*hir.Equality)
	b.generateSyntheticSelectCallee(id, b.syntheticFunctions().Equality, []sema.ExprId{k.Left, k.Right}, mode)
}

// generateFakeCallWithSingleParameterOfType is
// generateCalleeReferenceToFunctionWithSingleParameterOfSpecifiedType: resolves argument as the
// argument of a fake call of fun ACCEPT_SPECIFIC_TYPE_CALL(reference: <type>): Unit (the fake
// call is allocated in the arena, unreachable from the tree).
func (b *Transformer) generateFakeCallWithSingleParameterOfType(argument sema.ExprId, parameterType sema.TypeId) sema.ExprId {
	function := memberFunction(b.Session, SyntheticAcceptSpecificType, nil, []sema.ValueParam{valueParameter("reference", parameterType, 0)}, ts.Standard().Unit)
	source := b.E(argument).Source
	fake := b.Alloc(source, &hir.Call{Callee: hir.Reference{Kind: hir.RefNamed, Name: function.Data().Id.Name, HasName: true, Source: source},
		Arguments: []hir.Argument{{Expr: argument, Kind: hir.ArgPositional, Source: source}}, Origin: hir.OriginRegular}, 0)
	reference := b.generateCalleeReferenceWithCandidate(fake, function, []sema.ExprId{argument}, calls.KindSyntheticIdForCallableReferencesResolution, calls.ContextIndependent)
	b.storeNamedReference(fake, reference, source, true)
	return fake
}

func (b *Transformer) parameterTypeForSyntheticOuterCall(expected sema.TypeId) sema.TypeId {
	if expected != 0 && !b.isUnitOrFlexibleUnit(expected) {
		return expected
	}
	return ts.Standard().Any
}

// ResolveCallableReferenceWithSyntheticOuterCall is resolveCallableReferenceWithSyntheticOuterCall
// (expected 0: none).
func (b *Transformer) ResolveCallableReferenceWithSyntheticOuterCall(id sema.ExprId, expected sema.TypeId) sema.ExprId {
	fake := b.generateFakeCallWithSingleParameterOfType(id, b.parameterTypeForSyntheticOuterCall(expected))
	initialCallWasUnresolved := false
	if b.fakeCallIsInapplicable(fake) {
		// Resolve with any type to report INITIALIZER_TYPE_MISMATCH / NONE_APPLICABLE instead
		// of UNRESOLVED_REFERENCE.
		fake = b.generateFakeCallWithSingleParameterOfType(id, ts.Standard().Any)
		initialCallWasUnresolved = true
	}
	b.CompleteCall(fake, calls.ContextIndependent, false)
	b.updateErrorsIfNecessary(id, fake, initialCallWasUnresolved)
	return id
}

// ResolveAnonymousFunctionExpressionWithSyntheticOuterCall is
// resolveAnonymousFunctionExpressionWithSyntheticOuterCall: a lambda that is not a call argument
// is resolved as the argument of ACCEPT_SPECIFIC_TYPE_CALL(<expected type or Any>).
func (b *Transformer) ResolveAnonymousFunctionExpressionWithSyntheticOuterCall(id sema.ExprId, expected sema.TypeId) sema.ExprId {
	d := b.Kind(id).(*hir.AnonymousFunctionExpr).Decl
	key := b.Dkey(d)
	// storeContextForAnonymousFunction: the lambda is analyzed by completion.
	b.PendingLambdas[declInBody{b.BodyId, d}] = struct{}{}
	b.TopLevelLambdas[declInBody{b.BodyId, d}] = struct{}{}
	b.Ctx.AnonymousFunctionContexts[key] = b.Ctx.TowerDataContext().CreateSnapshot(true)
	if expected != 0 {
		expected = b.adaptExpectedTypeForLambdaIfNeeded(expected, d)
	}
	fake := b.generateFakeCallWithSingleParameterOfType(id, b.parameterTypeForSyntheticOuterCall(expected))
	fr, er := b.Xref(fake), b.Xref(id)
	h := b.DfaHost()
	b.DFA.EnterCallArguments(h, fr, true, []dfa.DeclKey{key})
	b.DFA.EnterAnonymousFunctionExpression(h, er, key)
	b.DFA.ExitCallArguments(h)
	candidate := b.Calls.candidateOf(fr)
	diagnosticsMark := len(b.Diagnostics)
	b.CompleteCall(fake, calls.ContextIndependent, false)
	b.analyzeRemainingLambdaArguments(fake)
	b.DFA.ExitFunctionCall(b.DfaHost(), fr, true, true)
	var diagnostic hir.ConeDiagnosticId
	if c := b.CalleeOf(fake); c != nil {
		switch c.Kind {
		case hir.RefConeError:
			diagnostic = c.ConeDiagnostic
		case hir.RefResolvedError:
			diagnostic = c.ResolvedError.Diagnostic
		}
	}
	if diagnostic == 0 {
		// resultingCall.arguments[0]: a SAM-converted lambda is wrapped into the conversion
		// (wrapInFunctionTypeConversionExpression), typed with the SAM type with the nullability
		// of the lambda (the parameter type has no type variables to substitute).
		if candidate == nil {
			return id
		}
		var samType sema.TypeId
		for _, s := range candidate.SamConversionInfosOfArguments() {
			if s.Expr == er {
				samType = s.Info.SamType
				break
			}
		}
		if samType == 0 {
			return id
		}
		return b.Alloc(b.E(id).Source, &hir.FunctionTypeConversion{Expression: id, Kind: hir.SamConversion}, b.TC.WithNullability(samType, false))
	}
	// withAdaptedError: a type mismatch of the whole lambda is reported by checkers on the
	// lambda with its own type; other errors wrap the lambda into an error expression.
	if candidate != nil {
		if actual, ok := b.wholeArgumentTypeMismatch(candidate, er); ok {
			b.Diagnostics = b.Diagnostics[:diagnosticsMark]
			b.SetTy(id, actual)
			return id
		}
	}
	source := b.E(id).Source
	b.Diagnostics = ConeToDiagnostics(b.File.Id, source, b.ConeOf(diagnostic), b.Diagnostics)
	return b.Alloc(source, &hir.ErrorExpr{Diagnostic: hir.NewDiagnostic(hir.DiagOther, "top-level lambda"), Expression: id}, b.Ty(id))
}

// wholeArgumentTypeMismatch is adaptForTypeMismatch: the actual type of the single
// ArgumentTypeMismatch on the whole argument, substituted with the fixed (non-error) variables.
func (b *Transformer) wholeArgumentTypeMismatch(candidate *calls.Candidate, argument dfa.ExprRef) (sema.TypeId, bool) {
	var actual sema.TypeId
	n := 0
	for _, d := range candidate.Diagnostics() {
		if d.Kind != calls.DArgumentTypeMismatch || d.Argument == nil {
			continue
		}
		if e, ok := d.Argument.Expr.BodyExpr(); ok && e == argument {
			actual = d.ActualType
			n++
		}
	}
	if n != 1 {
		return 0, false
	}
	system := candidate.System()
	fixed := system.FixedTypeVariables()
	var nonError []ts.ConstructorSubstitution
	for i, v := range fixed.Keys() {
		t := fixed.Values()[i]
		if !t.IsError() {
			nonError = append(nonError, ts.ConstructorSubstitution{Constructor: ts.TypeConstructor{Kind: ts.TCTypeVariable, Var: v}, Type: t})
		}
	}
	substituted := actual
	if s, ok := ts.NewConeTypeSubstitutorByTypeConstructor(nonError, false).SubstituteOrNull(b.TC, actual); ok {
		substituted = s
	}
	var outer []sema.TypeVarId
	for v := range system.OuterTypeVariables() {
		outer = append(outer, v)
	}
	return ts.RemoveTypeVariableTypesToErrors(b.TC, substituted, inference.TypeVariableNameForLambdaReturnType, outer), true
}

// adaptExpectedTypeForLambdaIfNeeded is ConeKotlinType.adaptExpectedTypeForLambdaIfNeeded: a
// lambda with an explicit parameter list for all parameters of an extension / context function
// type is typed as a plain function type.
func (b *Transformer) adaptExpectedTypeForLambdaIfNeeded(t sema.TypeId, lambda sema.DeclId) sema.TypeId {
	f, ok := b.Arena.Decl(lambda).Kind.(*hir.AnonymousFunctionDecl)
	if !ok || !f.HasExplicitParameterList || !b.TC.IsSomeFunctionType(t) {
		return t
	}
	lower := t.LowerBoundIfFlexible()
	attrs := lower.Attrs()
	isExtension := attrs.Flags&sema.AttrExtensionFunctionType != 0
	if !isExtension && attrs.ContextFunctionTypeParams == 0 {
		return t
	}
	if lower.Kind() != sema.KClass {
		return t
	}
	parametersIncludingReceiver := len(lower.TypeArguments()) - 1
	if parametersIncludingReceiver < 0 {
		parametersIncludingReceiver = 0
	}
	if len(f.ValueParameters) != parametersIncludingReceiver {
		return t
	}
	a := *attrs
	a.Flags &^= sema.AttrExtensionFunctionType
	a.ContextFunctionTypeParams = 0
	return lower.WithAttrs(&a)
}

// fakeCallIsInapplicable: reference is FirErrorReferenceWithCandidate && reference.diagnostic is
// ConeInapplicableCandidateError.
func (b *Transformer) fakeCallIsInapplicable(fake sema.ExprId) bool {
	c := b.CalleeOf(fake)
	return c != nil && c.Kind == hir.RefWithCandidate && c.ConeDiagnostic != 0
}

// updateErrorsIfNecessary is FirCallableReferenceAccess.updateErrorsIfNecessary.
func (b *Transformer) updateErrorsIfNecessary(reference, fake sema.ExprId, initialCallWasUnresolved bool) {
	var fakeDiagnostic hir.ConeDiagnosticId
	if c := b.CalleeOf(fake); c != nil {
		switch c.Kind {
		case hir.RefConeError:
			fakeDiagnostic = c.ConeDiagnostic
		case hir.RefResolvedError:
			fakeDiagnostic = c.ResolvedError.Diagnostic
		}
	}
	cp := b.CalleeOf(reference)
	if cp == nil {
		return
	}
	callee := *cp
	switch {
	case fakeDiagnostic != 0:
		switch callee.Kind {
		case hir.RefWithCandidate:
			callee.ConeDiagnostic = fakeDiagnostic
			b.SetCallee(reference, callee)
		case hir.RefResolvedNamed:
			b.SetCallee(reference, hir.Reference{Kind: hir.RefResolvedError, Source: callee.Source,
				ResolvedError: &hir.ResolvedErrorReference{Name: callee.Name, Symbol: callee.ResolvedSymbol, Diagnostic: fakeDiagnostic, Source: callee.Source}})
		}
	case initialCallWasUnresolved:
		// Several applicable overloads with target type Any: no overload was applicable with the
		// expected type, so OVERLOAD_RESOLUTION_AMBIGUITY becomes NONE_APPLICABLE.
		if callee.Kind == hir.RefConeError {
			if d := b.ConeOf(callee.ConeDiagnostic); d.Kind == ConeCall && d.Call.Factory == "OVERLOAD_RESOLUTION_AMBIGUITY" {
				d.Call.Factory = "NONE_APPLICABLE"
			}
		}
	}
}

// applySyntheticCallWrite is transformSyntheticCall of the results writer: the substituted type
// and the resolved callee of a synthetic call (its arguments are written by their own writes).
func (b *Transformer) applySyntheticCallWrite(e sema.ExprId, c *calls.ResolvedCallWrite) {
	name, source, previousError := c.Candidate.CallInfo.Name, b.E(e).Source, hir.ConeDiagnosticId(0)
	if ref, ok := b.SyntheticCallees[e]; ok && ref.Kind == hir.RefWithCandidate {
		name, source, previousError = ref.Name, ref.Source, ref.ConeDiagnostic
	}
	isContradiction := c.Callee.Diagnostic != nil && c.Candidate.LowestApplicability().IsSuccess()
	callee := b.resolvedCalleeOfWrite(e, name, source, previousError, c.Candidate, c.Callee)
	if !c.ResultType.IsError() && isContradiction {
		// Resolved after the arguments are written (writeResultTypesOfSyntheticCallBlocks).
		b.SyntheticCallsWithContradiction[e] = struct{}{}
	}
	// Read before the candidate is gone (transformSyntheticCallWithDataFlowTypeRefining);
	// elvis expressions are not refined.
	if c.Candidate.WasExpectedTypeAddedAsEqualityForSyntheticCall {
		if _, isElvis := b.Kind(e).(*hir.Elvis); !isElvis {
			b.SyntheticCallsWithEqualityExpectedType[e] = struct{}{}
		}
	}
	b.SetTy(e, c.ResultType)
	b.SyntheticCallees[e] = callee
}

func (b *Transformer) syntheticCallArguments(e sema.ExprId) []sema.ExprId {
	switch k := b.Kind(e).(type) {
	case *hir.When:
		out := make([]sema.ExprId, len(k.Branches))
		for i, br := range k.Branches {
			out[i] = br.Result
		}
		return out
	case *hir.Try:
		return tryArguments(k)
	case *hir.Elvis:
		return []sema.ExprId{k.Lhs, k.Rhs}
	case *hir.CheckNotNull:
		return []sema.ExprId{k.Argument}
	}
	return nil
}

func containsErrorType(t sema.TypeId) bool {
	return ts.Contains(t, func(x sema.TypeId) bool { return x.IsError() })
}

// writeResultTypesOfSyntheticCallBlocks is transformBlock of the results writer for the
// arguments of a written synthetic call: blocks get the type of their last expression (unless
// coerced to Unit).
func (b *Transformer) writeResultTypesOfSyntheticCallBlocks(e sema.ExprId) {
	arguments := b.syntheticCallArguments(e)
	for _, a := range arguments {
		b.writeBlockResultType(a)
	}
	// A conflict between the expected type and the inferred type: the expression gets the common
	// supertype of its arguments, so that INITIALIZER_TYPE_MISMATCH / RETURN_TYPE_MISMATCH is
	// reported.
	if _, ok := b.SyntheticCallsWithContradiction[e]; ok {
		delete(b.SyntheticCallsWithContradiction, e)
		if len(arguments) > 0 {
			argumentTypes := make([]sema.TypeId, len(arguments))
			improper := false
			for i, a := range arguments {
				argumentTypes[i] = b.ResolvedTypeOf(a)
				if ts.Contains(argumentTypes[i], func(x sema.TypeId) bool {
					return x.IsError() || x.Kind() == sema.KTypeVariable || x.Kind() == sema.KStub
				}) {
					improper = true
				}
			}
			if !improper {
				if t := ts.CommonSuperType(b.TC, argumentTypes); !containsErrorType(t) {
					b.SetTy(e, t)
				}
			}
		}
	}
	if _, ok := b.SyntheticCallsWithEqualityExpectedType[e]; ok {
		delete(b.SyntheticCallsWithEqualityExpectedType, e)
		b.refineTypeForDataFlow(e, arguments)
	}
}

// refineTypeForDataFlow is the computeBranchTypes + addRefinedTypeForDataFlow part of
// transformSyntheticCallWithDataFlowTypeRefining (EqualityConstraintForOperatorsUnderAssignments,
// 2.3): the equality constraint with the expected type makes x = if (c) a else b a T? for x: T?,
// but smart casts see the common supertype of the branches.
func (b *Transformer) refineTypeForDataFlow(e sema.ExprId, arguments []sema.ExprId) {
	var branchTypes []sema.TypeId
	switch k := b.Kind(e).(type) {
	case *hir.When:
		if k.Exhaustiveness == nil || !k.Exhaustiveness.IsExhaustive() {
			return
		}
		for _, a := range arguments {
			branchTypes = append(branchTypes, b.ResolvedTypeOf(a))
		}
	case *hir.Try:
		for _, a := range arguments {
			branchTypes = append(branchTypes, b.ResolvedTypeOf(a))
		}
	case *hir.CheckNotNull:
		branchTypes = []sema.TypeId{b.TC.MakeDefinitelyNotNullOrNotNull(b.ResolvedTypeOf(k.Argument), false)}
	default:
		return
	}
	// addRefinedTypeForDataFlow(branchTypes)
	currentType := b.ResolvedTypeOf(e)
	if b.isUnitOrFlexibleUnit(currentType) {
		return
	}
	for _, t := range branchTypes {
		if containsErrorType(t) {
			return
		}
	}
	refined := ts.CommonSuperType(b.TC, branchTypes)
	if !b.isUnitOrFlexibleUnit(refined) && currentType != refined && ts.IsSubtypeOfCtx(b.TC, refined, currentType, true) {
		attrs := *currentType.Attrs()
		attrs.RefinedTypeForDataFlow = refined
		b.SetTy(e, currentType.WithAttrs(&attrs))
	}
}

func (b *Transformer) writeBlockResultType(blk sema.ExprId) {
	if _, ok := b.Kind(blk).(*hir.Block); !ok {
		return
	}
	last := b.LastExpression(blk)
	if last == 0 {
		return
	}
	b.writeBlockResultType(last)
	if _, ok := b.UnitCoercedBlocks[blk]; ok {
		return
	}
	if t := b.Ty(last); t != 0 {
		b.SetTy(blk, t)
	}
}

// writeSafeCallTypes is transformSafeCallExpression of the results writer: safe calls whose
// selector was written get the selector's final type
// (propagateTypeFromQualifiedAccessAfterNullCheck), in the tree of root including bodies of
// lambdas.
func (b *Transformer) writeSafeCallTypes(root sema.ExprId, written map[sema.ExprId]struct{}) {
	if len(written) == 0 {
		return
	}
	type item struct {
		e    sema.ExprId
		done bool
	}
	// Post-order: inner safe calls (a?.b?.c) first.
	stack := []item{{root, false}}
	var children []sema.ExprId
	for len(stack) > 0 {
		it := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if it.done {
			if k, ok := b.Kind(it.e).(*hir.SafeCall); ok {
				if _, w := written[b.UnwrapSmartcastExpression(k.Selector)]; w {
					b.propagateTypeFromQualifiedAccessAfterNullCheck(it.e)
				}
			}
			continue
		}
		stack = append(stack, item{it.e, true})
		kind := b.Kind(it.e)
		if k, ok := kind.(*hir.AnonymousFunctionExpr); ok {
			if f, ok := b.Arena.Decl(k.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.Body != nil {
				stack = append(stack, item{f.Body.Root, false})
			}
			continue
		}
		children = children[:0]
		ForEachChild(kind, func(c sema.ExprId) { children = append(children, c) })
		if k, ok := kind.(*hir.Block); ok {
			for _, st := range k.Statements {
				if st.IsDecl {
					if p, ok := b.Arena.Decl(st.Decl).Kind.(*hir.PropertyDecl); ok && p.Initializer != nil && p.Initializer.Body == b.BodyId {
						children = append(children, p.Initializer.Root)
					}
				}
			}
		}
		for _, c := range children {
			stack = append(stack, item{c, false})
		}
	}
}

// IsSyntheticCall: e is a synthetic call (its callee is in SyntheticCallees).
func (b *Transformer) IsSyntheticCall(e sema.ExprId) bool {
	_, ok := b.SyntheticCallees[e]
	return ok
}
