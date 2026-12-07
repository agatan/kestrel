package calls

// Port of FirOverloadByLambdaReturnTypeResolver.kt via
// crates/kestrel_resolve/src/calls/overloads/by_lambda_return_type.rs.
//
// @OverloadResolutionByLambdaReturnType: when several candidates take the same lambda, the lambda
// is analyzed once (with the first candidate) and its return arguments are checked against every
// candidate. Inside a PCLA lambda the input types of the lambda are semi-fixed first, so that the
// candidates agree on them.

import (
	"slices"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

var overloadResolutionByLambdaReturnType = sema.TopLevelClassId(sema.ParseFqName("kotlin"), sema.Identifier("OverloadResolutionByLambdaReturnType"))

func hasOverloadByLambdaAnnotation(c *Candidate) bool {
	s := c.Symbol()
	return s.Kind == SymbolCallable && hasAnnotation(s.Callable, overloadResolutionByLambdaReturnType)
}

// reduceCandidatesByLambdaReturnType is FirOverloadByLambdaReturnTypeResolver.reduceCandidates(
// call, allCandidates, bestCandidates).
func reduceCandidatesByLambdaReturnType(h Host, all, best []*Candidate) []*Candidate {
	if len(best) <= 1 || h.Session().Supports(ts.EagerLambdaAnalysis) {
		return best
	}
	var withAnnotation []*Candidate
	for _, c := range all {
		if hasOverloadByLambdaAnnotation(c) {
			withAnnotation = append(withAnnotation, c)
		}
	}
	if len(withAnnotation) == 0 {
		return best
	}
	var withoutAnnotation []*Candidate
	for _, c := range best {
		if !slices.Contains(withAnnotation, c) {
			withoutAnnotation = append(withoutAnnotation, c)
		}
	}
	newCandidates, ok := analyzeLambdaAndReduce(h, best)
	if !ok {
		return best
	}
	specific := ChooseMaximallySpecificCandidates(h, newCandidates)
	if len(specific) > 1 && slices.ContainsFunc(withoutAnnotation, func(c *Candidate) bool { return slices.Contains(specific, c) }) {
		specific = slices.DeleteFunc(slices.Clone(specific), func(c *Candidate) bool { return slices.Contains(withAnnotation, c) })
		if len(specific) == 1 {
			specific[0].AddDiagnostic(Diagnostic(DCandidateChosenUsingOverloadResolutionByLambdaAnnotation))
		}
	}
	return specific
}

type candidateLambda struct {
	candidate *Candidate
	atom      *PostponedAtom
}

// analyzeLambdaAndReduce is
// analyzeLambdaAndReduceNumberOfCandidatesRegardingOverloadResolutionByLambdaReturnType (false:
// null).
func analyzeLambdaAndReduce(h Host, candidates []*Candidate) ([]*Candidate, bool) {
	if slices.ContainsFunc(candidates, func(c *Candidate) bool { return !c.IsSuccessful() }) {
		return candidates, true
	}
	// (candidate, lambda) for the single not analyzed lambda shared by all candidates.
	var lambdas []candidateLambda
	var lambdaExpr ExprRef
	hasLambdaExpr := false
	for _, c := range candidates {
		for _, a := range c.PostponedAtoms {
			if a.Kind != PostponedResolvedLambda || a.Analyzed {
				continue
			}
			switch {
			case !hasLambdaExpr:
				lambdaExpr, hasLambdaExpr = a.AnonymousFunction.Expr, true
			case lambdaExpr != a.AnonymousFunction.Expr:
				return nil, false
			}
			lambdas = append(lambdas, candidateLambda{c, a})
		}
	}
	if len(lambdas) == 0 {
		return nil, false
	}
	x := h.Session().Ctx
	n := len(lambdas[0].atom.ParameterTypes)
	for _, l := range lambdas {
		if len(l.atom.ParameterTypes) != n {
			return nil, false
		}
		if e := l.atom.ExpectedTypeOf(); e == 0 || !x.IsSomeFunctionType(e) {
			return nil, false
		}
	}
	var session *PclaSession
	if is := h.InferenceSession(); is != nil {
		session = is.PCLA
	}
	for _, l := range lambdas {
		RunCompletionForCall(h, l.candidate, inference.CompletionUntilFirstLambda, InitialTypeOfCandidate(h, l.candidate))
		if session != nil {
			for _, t := range l.atom.lambdaInputTypes() {
				session.SemiFixTypeVariablesAllowingFixationToOtherOnes(t, l.candidate.System())
			}
		}
	}
	var semiFixed []inference.VarType
	if session != nil {
		semiFixed = session.SemiFixed()
	}
	var first []sema.TypeId
	for i, l := range lambdas {
		s := l.candidate.System().BuildCurrentSubstitutorWith(semiFixed)
		input := l.atom.lambdaInputTypes()
		types := make([]sema.TypeId, len(input))
		for j, t := range input {
			types[j] = ts.SubstituteOrSelf(s, x, t)
		}
		if i == 0 {
			first = types
		} else if !slices.Equal(types, first) {
			return nil, false
		}
	}
	for _, l := range lambdas {
		prepareLambdaAtomForFactoryPattern(h, l.atom, l.candidate)
	}
	// PCLA is not used for this lambda (the case did not work in K1 either).
	mode := lambdaAnalysisMode{forOverloadByLambdaReturnType: true, allowFixationToOtherTypeVariables: len(semiFixed) != 0}
	results := analyzeLambdaWith(h, lambdas[0].candidate, lambdas[0].atom, mode)
	for _, l := range lambdas[1:] {
		fresh := make([]*Atom, len(results.returnAtoms))
		for i, a := range results.returnAtoms {
			fresh[i] = a.MakeFreshCopy()
		}
		applyResultsOfAnalyzedLambdaToCandidateSystem(h, l.candidate, l.atom, fresh, &results, semiFixed)
	}
	var successful []*Candidate
	for _, c := range candidates {
		if c.IsSuccessful() {
			successful = append(successful, c)
		}
	}
	if len(successful) == 0 {
		return candidates, true
	}
	return successful, true
}
