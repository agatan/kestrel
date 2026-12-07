package calls

// Port of the core of FirCallCompletionResultsWriterTransformer.kt via
// crates/kestrel_resolve/src/calls/completion/results.rs. Instead of transforming the call tree,
// the writer produces CompletionWrites for body resolution to apply, in visiting order (a call
// before its arguments, a lambda before the calls of its return expressions). Not ported yet:
// updateSubstitutedMemberIfReceiverContainsTypeVariable, wrapping arguments in SAM/function-kind
// conversion expressions (the conversions are reported in the write instead), collection
// literals.

import (
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ReceiverWrite is a receiver or context argument of a resolved call: an expression, an
// implicit receiver / context parameter value (this@... to materialize) or a stub (callable
// reference LHS type).
type ReceiverWrite struct {
	Kind     AtomExprKind
	Expr     ExprRef
	Implicit *towerdata.ImplicitValue
	StubType sema.TypeId
}

func receiverWriteOf(a *Atom) *ReceiverWrite {
	if a == nil {
		return nil
	}
	return &ReceiverWrite{Kind: a.Expr.Kind, Expr: a.Expr.Expr, Implicit: a.Expr.Value, StubType: a.Expr.Type}
}

// CalleeWrite is the resolved callee written into a call: FirResolvedNamedReference, or
// FirResolvedErrorReference (Diagnostic non-nil) of an unsuccessful candidate.
type CalleeWrite struct {
	Symbol     CandidateSymbol
	Diagnostic *ConeCallDiagnostic
}

// ExprParam is an (argument expression, parameter) pair.
type ExprParam struct {
	Expr  ExprRef
	Param ParamRef
}

// ExprType is an (expression, type) pair.
type ExprType struct {
	Expr ExprRef
	Type sema.TypeId
}

// ResolvedCallWrite are the results for one call (transformFunctionCall /
// transformQualifiedAccessExpression / transformDelegatedConstructorCall).
type ResolvedCallWrite struct {
	Expr      ExprRef
	Candidate *Candidate
	Callee    CalleeWrite
	// ResultType is resultType (substituted, approximated).
	ResultType sema.TypeId
	// TypeArguments are the inferred type arguments (one per type parameter of the callee).
	TypeArguments     []sema.TypeId
	DispatchReceiver  *ReceiverWrite
	ExtensionReceiver *ReceiverWrite
	ContextArguments  []ReceiverWrite
	// ArgumentMapping maps argument expressions (unwrapped from named/spread wrappers) to their
	// parameter, in argument order (FirResolvedArgumentList.mapping).
	ArgumentMapping []ExprParam
	// ArgumentExpectedTypes are the substituted expected types of the arguments.
	ArgumentExpectedTypes []ExprType
	SamConversions        []exprSam
	FunctionConversions   []exprConversion
}

// LambdaWrite are the results for a lambda (transformAnonymousFunction).
type LambdaWrite struct {
	Expr                  ExprRef
	ReceiverType          sema.TypeId // 0: none
	ContextParameterTypes []sema.TypeId
	ParameterTypes        []sema.TypeId
	ReturnType            sema.TypeId
	// FunctionType is the type of the anonymous function expression.
	FunctionType sema.TypeId
}

// CallableReferenceWrite are the results for a callable reference
// (transformCallableReferenceAccess).
type CallableReferenceWrite struct {
	Expr         ExprRef
	Reference    *NamedReference
	ResolvedType sema.TypeId
	Call         *ResolvedCallWrite
}

// CompletionWriteKind tags a CompletionWrite.
type CompletionWriteKind uint8

const (
	WriteCall CompletionWriteKind = iota
	WriteLambda
	WriteCallableReference
	// WriteSubstituteAfterPCLA is FirTypeVariablesAfterPCLATransformer: substitute the final types
	// into every expression type and type reference of a lambda analyzed with PCLA (Expr: the
	// lambda).
	WriteSubstituteAfterPCLA
	// WriteExpressionType: the final type of an argument expression (integer literals
	// approximated to the expected type).
	WriteExpressionType
)

// CompletionWrite is one write of the completion results writer.
type CompletionWrite struct {
	Kind              CompletionWriteKind
	Expr              ExprRef
	Call              *ResolvedCallWrite
	Lambda            *LambdaWrite
	CallableReference *CallableReferenceWrite
	Substitutor       ts.Substitutor
	Type              sema.TypeId
}

// resultsWriter is FirCallCompletionResultsWriterTransformer with its final substitutor.
type resultsWriter struct {
	substitutor ts.Substitutor
	writes      []CompletionWrite
}

func newResultsWriter(s ts.Substitutor) *resultsWriter { return &resultsWriter{substitutor: s} }

// finallySubstitute is finallySubstituteOrSelf (lambda signatures, callable reference types): the
// final substitution with integer literal types approximated.
func (w *resultsWriter) finallySubstitute(h Host, t sema.TypeId) sema.TypeId {
	return ts.ApproximateIntegerLiteralType(ts.SubstituteOrSelf(w.substitutor, h.Session().Ctx, t), 0)
}

// substituteResultType is substituteType (result types of calls and accesses): the final
// substitution approximated with IntermediateApproximationToSupertypeAfterCompletionInK2 (which
// keeps captured types), without @Exact.
func (w *resultsWriter) substituteResultType(h Host, t sema.TypeId) sema.TypeId {
	s := w.finallySubstitute(h, t)
	if a, ok := h.Session().Approximator.ApproximateToSuperType(s, ts.Conf{Kind: ts.ConfIntermediateApproximationToSupertypeAfterCompletionInK2}); ok {
		s = a
	}
	return removeExactAttribute(s)
}

func (w *resultsWriter) finalTypeOfCall(h Host, c *Candidate, initial sema.TypeId) sema.TypeId {
	return w.substituteCallResultType(h, c, initial)
}

// substituteCallResultType is resolvedType.substituteType(candidate,
// prepareCustomReturnTypeSubstitutorForFunctionCall() ?: finalSubstitutor).
func (w *resultsWriter) substituteCallResultType(h Host, c *Candidate, t sema.TypeId) sema.TypeId {
	overrides := customReturnTypeOverrides(h, w.substitutor, c)
	if overrides == nil {
		return w.substituteResultType(h, t)
	}
	// The call's type before completion (candidate.substitutor applied, its variables not fixed
	// yet): the overrides replace the variables themselves.
	x := h.Session().Ctx
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		panic("calls: overrides are made for constructors only")
	}
	initial := ts.SubstituteOrSelf(c.Substitutor(), x, h.ReturnType(s.Callable))
	// ChainedSubstitutor(overrides, finalSubstitutor): the overriding values are final types.
	return w.substituteResultType(h, ts.SubstituteOrSelf(overrides, x, initial))
}

// writeCall writes a completed call and its argument tree to target: the expression the
// candidate was completed as (the receiver access of an implicit invoke shares its call site
// with the invoke call, so the call site is not always it).
func (w *resultsWriter) writeCall(h Host, c *Candidate, target ExprRef) {
	x := h.Session().Ctx
	resultType := w.substituteCallResultType(h, c, InitialTypeOfCandidate(h, c))
	// hasAdditionalResolutionErrors: an empty intersection inferred at completion turns the
	// reference into an error reference even when it is only a warning.
	additionalErrors := false
	if c.SystemInitialized() {
		for _, e := range c.Errors() {
			if e.Kind == inference.ErrInferredEmptyIntersection {
				additionalErrors = true
				break
			}
		}
	}
	callee := CalleeWrite{Symbol: c.Symbol()}
	if !c.IsSuccessful() || additionalErrors {
		callee.Diagnostic = CreateConeDiagnosticForCandidateWithError(c.LowestApplicability(), c)
	}
	typeArguments := w.computeTypeArguments(h, c)
	// integerOperatorApproximator on the receivers of calls to non-wrapped declarations.
	s := c.Symbol()
	if !(s.Kind == SymbolCallable && isWrappedIntegerOperator(s.Callable)) {
		var dispatchExpected, extensionExpected sema.TypeId
		if s.Kind == SymbolCallable {
			dispatchExpected = memberscope.DispatchReceiverType(h.Session().Scopes.Env, s.Callable)
			if c.IsSuccessful() {
				extensionExpected = receiverTypeOf(s.Callable)
			}
		}
		for _, r := range [2]struct {
			a        *Atom
			expected sema.TypeId
		}{{c.DispatchReceiver(), dispatchExpected}, {c.ChosenExtensionReceiver(), extensionExpected}} {
			if r.a == nil || r.a.Expr.Kind != AtomExprBody {
				continue
			}
			e := r.a.Expr.Expr
			if t := h.ResolvedType(e); t.Kind() == sema.KIntegerLiteral {
				w.writes = append(w.writes, CompletionWrite{Kind: WriteExpressionType, Expr: e, Type: x.GetApproximatedIntegerLiteralType(x.TypeConstructor(t), r.expected)})
			}
		}
	}
	var mapping []ExprParam
	var expectedTypes []ExprType
	var nested []*Atom
	if c.ArgumentMappingInitialized() {
		sig := c.Signature()
		for _, ap := range c.ArgumentMapping() {
			if ap.Argument.Expr.Kind != AtomExprBody {
				continue
			}
			e := ap.Argument.Expr.Expr
			mapping = append(mapping, ExprParam{e, ap.Param})
			if sig != nil {
				p := ap.Param.Get(sig)
				t := p.Type
				if p.VarargElement != 0 && ap.Argument.Wrapper == nil {
					t = p.VarargElement
				}
				// Candidates that failed before their fresh variables were created (argument
				// mapping errors) have no substitutor.
				if c.SubstitutorInitialized() {
					t = ts.SubstituteOrSelf(c.Substitutor(), x, t)
				}
				expectedTypes = append(expectedTypes, ExprType{e, ts.SubstituteOrSelf(w.substitutor, x, t)})
			}
		}
		nested = c.Arguments()
	}
	call := &ResolvedCallWrite{Expr: target, Candidate: c, Callee: callee, ResultType: resultType, TypeArguments: typeArguments,
		DispatchReceiver: receiverWriteOf(c.DispatchReceiver()), ExtensionReceiver: receiverWriteOf(c.ChosenExtensionReceiver()), ArgumentMapping: mapping,
		ArgumentExpectedTypes: expectedTypes, SamConversions: c.SamConversionInfosOfArguments(), FunctionConversions: c.ArgumentsWithFunctionKindConversion()}
	if cas, _ := c.ContextArguments(); len(cas) != 0 {
		call.ContextArguments = make([]ReceiverWrite, len(cas))
		for i, a := range cas {
			call.ContextArguments[i] = *receiverWriteOf(a)
		}
	}
	w.writes = append(w.writes, CompletionWrite{Kind: WriteCall, Expr: call.Expr, Call: call})
	for _, a := range nested {
		var expected sema.TypeId
		if a.Expr.Kind == AtomExprBody {
			for _, et := range expectedTypes {
				if et.Expr == a.Expr.Expr {
					expected = et.Type
					break
				}
			}
		}
		w.writeAtom(h, a, expected)
	}
	// runPCLARelatedTasksForCandidate
	for _, a := range c.PostponedPCLACalls() {
		w.writeAtom(h, a, 0)
	}
	for _, l := range c.LambdasAnalyzedWithPCLA() {
		w.writes = append(w.writes, CompletionWrite{Kind: WriteSubstituteAfterPCLA, Expr: l, Substitutor: w.substitutor})
	}
}

// computeTypeArguments is computeTypeArguments: the fixed types of the candidate's fresh
// variables.
func (w *resultsWriter) computeTypeArguments(h Host, c *Candidate) []sema.TypeId {
	fresh := c.FreshVariables()
	if len(fresh) == 0 {
		return nil
	}
	ss := h.Session()
	x := ss.Ctx
	out := make([]sema.TypeId, len(fresh))
	for i, v := range fresh {
		// A written argument whose type is an error keeps it.
		if m := c.TypeArgumentMapping; m.IsMapped && i < len(m.Mapped) && m.Mapped[i].Kind == TypeArgType && x.FullyExpandedType(m.Mapped[i].Type).Kind() == sema.KError {
			out[i] = m.Mapped[i].Type
			continue
		}
		s := ts.SubstituteOrSelf(w.substitutor, x, sema.TypeVariableType(v, false))
		if a, ok := ss.Approximator.ApproximateToSuperType(s, ts.Conf{Kind: ts.ConfTypeArgumentApproximationAfterCompletionInK2}); ok {
			s = a
		}
		out[i] = removeExactAttribute(s)
	}
	return out
}

func (w *resultsWriter) writeAtom(h Host, a *Atom, expected sema.TypeId) {
	switch a.Kind {
	case AtomWithCandidate:
		target := a.Candidate.CallInfo.CallSite.Expr
		if e, ok := a.Expr.BodyExpr(); ok {
			target = e
		}
		w.writeCall(h, a.Candidate, target)
	case AtomWithSingleChild, AtomWithPostponedChild:
		if a.SubAtom != nil {
			w.writeAtom(h, a.SubAtom, expected)
		}
	case AtomPostponed:
		w.writePostponed(h, a.Postponed)
	case AtomSimpleLeaf:
		if a.Expr.Kind == AtomExprBody {
			if t := h.ResolvedType(a.Expr.Expr); t.Kind() == sema.KIntegerLiteral {
				x := h.Session().Ctx
				w.writes = append(w.writes, CompletionWrite{Kind: WriteExpressionType, Expr: a.Expr.Expr, Type: x.GetApproximatedIntegerLiteralType(x.TypeConstructor(t), expected)})
			}
		}
	}
}

func (w *resultsWriter) writePostponed(h Host, p *PostponedAtom) {
	x := h.Session().Ctx
	switch p.Kind {
	case PostponedResolvedLambda:
		sub := func(t sema.TypeId) sema.TypeId { return w.finallySubstitute(h, t) }
		f := p.AnonymousFunction
		coerce := p.CoerceFirstParameterToExtensionReceiver
		var receiver sema.TypeId
		if !coerce && p.ReceiverType != 0 {
			receiver = sub(p.ReceiverType)
		}
		parameters := make([]sema.TypeId, 0, len(p.ParameterTypes)+1)
		if coerce && p.ReceiverType != 0 {
			parameters = append(parameters, sub(p.ReceiverType))
		}
		for _, t := range p.ParameterTypes {
			parameters = append(parameters, sub(t))
		}
		contextParameters := make([]sema.TypeId, len(p.ContextParameterTypes))
		for i, t := range p.ContextParameterTypes {
			contextParameters[i] = sub(t)
		}
		// expectedReturnType of transformAnonymousFunction, then computeReturnType for a lambda with
		// a bare return@label: the lambda's resolved returnTypeRef when its body was analyzed with
		// an expected return type, else Unit (ImplicitUnit.Return).
		hasBareReturn := false
		if f.IsLambda {
			for _, a := range p.ReturnStatements {
				if a.Expr.Kind == AtomExprBody && h.IsImplicitUnitOfBareReturn(a.Expr.Expr) {
					hasBareReturn = true
					break
				}
			}
		}
		declared := f.ReturnType
		if declared == 0 {
			declared = p.AnalyzedReturnTypeRef
		}
		var returnType sema.TypeId
		switch {
		case hasBareReturn && declared != 0:
			returnType = sub(declared)
		case hasBareReturn:
			returnType = ts.Standard().Unit
		default:
			expected := sub(p.ReturnType())
			// computeReturnType(isPassedAsFunctionArgument = true) of a lambda: the common supertype
			// of its return expressions when it is Unit, else the expected return type.
			unitOrFlexibleUnit := func(t sema.TypeId) bool { return ts.IsUnit(x.FullyExpandedType(t).LowerBoundIfFlexible()) }
			returnType = expected
			if f.IsLambda && f.ReturnType == 0 && !unitOrFlexibleUnit(expected) {
				var types []sema.TypeId
				for _, a := range p.ReturnStatements {
					if a.Expr.Kind == AtomExprBody {
						types = append(types, sub(h.ResolvedType(a.Expr.Expr)))
					}
				}
				common := ts.Standard().Unit
				if len(types) != 0 {
					common = ts.CommonSuperType(x, types)
				}
				if ts.IsUnit(x.FullyExpandedType(common)) {
					returnType = common
				}
			}
		}
		// computeReturnType: a lambda expected to return Unit or a flexible Unit returns Unit, so
		// its return statements are checked against Unit (KT-66909).
		if f.IsLambda && ts.IsUnit(x.FullyExpandedType(returnType).LowerBoundIfFlexible()) {
			returnType = ts.Standard().Unit
		}
		kind := sema.FunctionKind
		switch {
		case f.IsSuspend:
			kind = sema.SuspendFunctionKind
		case p.HasExpectedFunctionTypeKind:
			kind = p.ExpectedFunctionTypeKind.NonReflectKind()
		}
		declaredParameters, functionReceiver := parameters, receiver
		if coerce && len(parameters) != 0 {
			declaredParameters, functionReceiver = parameters[1:], parameters[0]
		}
		functionType := createFunctionType(kind, declaredParameters, functionReceiver, returnType, contextParameters, false)
		w.writes = append(w.writes, CompletionWrite{Kind: WriteLambda, Expr: f.Expr, Lambda: &LambdaWrite{Expr: f.Expr, ReceiverType: receiver,
			ContextParameterTypes: contextParameters, ParameterTypes: parameters, ReturnType: returnType, FunctionType: functionType}})
		for _, r := range p.ReturnStatements {
			w.writeAtom(h, r, returnType)
		}
	case PostponedLambdaWithTypeVariableAsExpectedType:
		if p.SubAtom != nil {
			w.writePostponed(h, p.SubAtom)
		}
	case PostponedResolvedCallableReference:
		resolved := x.CreateErrorType("Unresolved callable reference", 0)
		if t := p.ResultingTypeForCallableReference; t != 0 {
			resolved = w.finallySubstitute(h, t)
		}
		var call *ResolvedCallWrite
		if r := p.ResultingReference; r != nil && r.Kind == RefWithCandidate {
			before := len(w.writes)
			w.writeCall(h, r.Candidate, r.Candidate.CallInfo.CallSite.Expr)
			if w.writes[before].Kind == WriteCall {
				call = w.writes[before].Call
			}
			w.writes = append(w.writes[:before], w.writes[before+1:]...)
		}
		w.writes = append(w.writes, CompletionWrite{Kind: WriteCallableReference, Expr: p.Expr, CallableReference: &CallableReferenceWrite{Expr: p.Expr,
			Reference: p.ResultingReference, ResolvedType: resolved, Call: call}})
	}
}

// customReturnTypeOverrides is prepareCustomReturnTypeSubstitutorForFunctionCall: a call of a
// Java constructor or SAM constructor with explicit type arguments gets J<T> for J<T>(), not the
// J<T!> its flexible explicit-argument constraints infer. Returns the overriding part of the
// chained substitutor (nil where finalSubstitutor is used).
func customReturnTypeOverrides(h Host, base ts.Substitutor, c *Candidate) ts.Substitutor {
	m := c.TypeArgumentMapping
	s := c.Symbol()
	if !m.IsMapped || s.Kind != SymbolCallable || (!isJavaConstructor(s.Callable) && !isSyntheticSamConstructor(s.Callable)) {
		return nil
	}
	x := h.Session().Ctx
	var overriding []ts.ConstructorSubstitution
	for i, v := range c.FreshVariables() {
		b, ok := base.SubstituteOrNull(x, sema.TypeVariableType(v, false))
		if !ok || b.Kind() != sema.KFlexible || i >= len(m.Mapped) || m.Mapped[i].Kind != TypeArgType {
			continue
		}
		overriding = append(overriding, ts.ConstructorSubstitution{Constructor: ts.TypeConstructor{Kind: ts.TCTypeVariable, Var: v}, Type: x.WithNullabilityOf(b, m.Mapped[i].Type)})
	}
	if len(overriding) == 0 {
		return nil
	}
	return ts.NewConeTypeSubstitutorByTypeConstructor(overriding, false)
}

// isJavaConstructor is isJavaConstructor: the unwrapped constructor has the Enhancement origin.
func isJavaConstructor(s sema.CallableSymbol) bool {
	s = memberscope.UnwrapSubstitutionOverrides(s)
	return s.Kind() == sema.CallableConstructor && firjava.EnhancedMemberInfoOf(s) != nil
}

// isSyntheticSamConstructor is isSyntheticSamConstructor.
func isSyntheticSamConstructor(s sema.CallableSymbol) bool {
	o := s.Data().Origin
	return o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynSamConstructor
}

// removeExactAttribute is removeExactAttribute().
func removeExactAttribute(t sema.TypeId) sema.TypeId {
	a := ts.Attributes(t)
	if a.Flags&sema.AttrExact == 0 {
		return t
	}
	a.Flags &^= sema.AttrExact
	return t.WithAttrs(&a)
}
