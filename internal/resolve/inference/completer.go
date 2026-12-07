package inference

// Port of ConstraintSystemCompleter.kt via crates/kestrel_resolve/src/inference/completer.rs. The
// FIR-specific parts (the ConeResolutionAtom tree walked by processCandidatesAndPostponedAtoms,
// the analysis of lambdas / callable references / collection literals, the transformation of
// a lambda atom with a revised expected type) come from body resolution through
// CompletionHost.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/sema"
)

// StaticReceiverState is StateForAtomWithExpectedTypeAsStaticReceiver<*> (opaque to the
// completer).
type StaticReceiverState any

// CompletionHost is what ConstraintSystemCompleter needs from body resolution: the top-level
// atoms of the call tree being completed and the PostponedAtomAnalyzer.
type CompletionHost interface {
	// OrderedNotAnalyzedPostponedArguments is getOrderedNotAnalyzedPostponedArguments(topLevelAtoms).
	OrderedNotAnalyzedPostponedArguments() []PostponedAtom
	// OrderedTypeVariables are the type variables of the call tree in
	// processCandidatesAndPostponedAtoms order (duplicates and fixed ones are filtered).
	OrderedTypeVariables() []sema.TypeVarId
	// FindStatementOfFirstAtomWithVariable is findStatementOfFirstAtomWithVariable.
	FindStatementOfFirstAtomWithVariable(v sema.TypeVarId) (ElementRef, bool)
	// FirstTopLevelAtomExpression is topLevelAtoms.firstOrNull()?.expression.
	FirstTopLevelAtomExpression() (ElementRef, bool)
	// Analyze is PostponedAtomAnalyzer.analyze(atom: ConeFunctionLikeAtom, withPCLASession).
	Analyze(s *System, atom PostponedAtom, withPCLASession bool)
	// AnalyzeContextSensitiveAlternative is PostponedAtomAnalyzer.analyze(atom:
	// ConeContextSensitiveAlternativeForQualifierAtom).
	AnalyzeContextSensitiveAlternative(s *System, atom PostponedAtom)
	// AnalyzeStaticReceiverState is PostponedAtomAnalyzer.analyze(state).
	AnalyzeStaticReceiverState(s *System, state StaticReceiverState)
	// FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation: the maximal state and whether it
	// is StateForAtomWithExpectedTypeAsStaticReceiver.NonTvExpected (false: none).
	FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation(s *System, postponed []PostponedAtom, dp *DependencyProvider) (state StaticReceiverState, nonTvExpected, ok bool)
	// TransformToResolvedLambda is ConeLambdaWithTypeVariableAsExpectedTypeAtom.transformToResolvedLambda.
	TransformToResolvedLambda(s *System, atom PostponedAtom, revisedExpectedType sema.TypeId)
	// IsIDEMode is languageVersionSettings.getFlag(AnalysisFlags.ideMode).
	IsIDEMode() bool
}

// lambdaTracker is ConstraintSystemCompleter.AnalyzerWithLambdaTracker.
type lambdaTracker struct {
	host                 CompletionHost
	stopAtFirstLambda    bool
	hadLambdaToStopAfter bool
}

func (t *lambdaTracker) analyze(s *System, atom PostponedAtom, withPCLASession bool) {
	if t.stopAtFirstLambda && atom.Kind().IsLambdaAtom() {
		t.hadLambdaToStopAfter = true
		return
	}
	t.host.Analyze(s, atom, withPCLASession)
}

func functionLikeList(atoms []PostponedAtom) []FunctionLikeAtom {
	var out []FunctionLikeAtom
	for _, a := range atoms {
		if f, ok := a.(FunctionLikeAtom); ok {
			out = append(out, f)
		}
	}
	return out
}

func revisableList(atoms []PostponedAtom) []RevisableAtom {
	var out []RevisableAtom
	for _, a := range atoms {
		if r, ok := a.(RevisableAtom); ok {
			out = append(out, r)
		}
	}
	return out
}

// Complete is ConstraintSystemCompleter.complete(c, completionMode, topLevelAtoms,
// candidateReturnType, context, analyzer, isUntilFirstLambda).
func (s *System) Complete(mode CompletionMode, topLevelType sema.TypeId, host CompletionHost, isUntilFirstLambda bool) {
	c := s.Ctx()
	features := s.Components.Features
	topLevelTypeVariables := c.ExtractTypeVariables(topLevelType)
	t := &lambdaTracker{host: host, stopAtFirstLambda: isUntilFirstLambda}
completion:
	for {
		if t.hadLambdaToStopAfter {
			return
		}
		if mode.ShouldForkPointConstraintsBeResolved() {
			s.ResolveForkPointsConstraints()
		}
		// TODO upstream: This is very slow, KT-59680
		postponed := host.OrderedNotAnalyzedPostponedArguments()
		var dependingOnFunctionType []PostponedAtom
		for _, a := range postponed {
			if _, ok := a.(FunctionLikeAtom); ok {
				dependingOnFunctionType = append(dependingOnFunctionType, a)
			}
		}
		// Obsolete step for @OverloadResolutionByLambdaReturnType.
		if !features.EagerLambdaAnalysis && mode.IsUntilFirstLambda() && s.hasLambdaToAnalyze(functionLikeList(dependingOnFunctionType)) {
			return
		}
		if s.analyzeContextSensitiveResolutionAlternatives(postponed, t) {
			continue
		}
		// Stage 1: analyze lambdas and callable references with fixed parameter types.
		if ready := s.findPostponedArgumentWithFixedInputTypes(functionLikeList(dependingOnFunctionType)); ready != nil {
			t.analyze(s, ready, false)
			continue
		}
		variableForFixation, hasVariable := s.findFirstVariableForFixationInCall(host, postponed, mode, topLevelType)
		// No postponed arguments and no variables ready for fixation: nothing to do.
		if len(postponed) == 0 && !hasVariable {
			break
		}
		// Atoms with revisable expected types: the expected type may be revised to a more
		// specific one (stage 2) and the lambda atom replaced with a resolved one (stage 4).
		var withRevisableType []PostponedAtom
		for _, a := range postponed {
			if _, ok := a.(RevisableAtom); ok {
				withRevisableType = append(withRevisableType, a)
			}
		}
		dp := NewDependencyProvider(s, postponed, topLevelType)
		state, nonTvExpected, hasState := host.FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation(s, postponed, dp)
		if hasState && nonTvExpected {
			host.AnalyzeStaticReceiverState(s, state)
			continue
		}
		// Stage 2: collect parameter types for postponed arguments.
		if s.CollectParameterTypesAndBuildNewExpectedTypes(revisableList(withRevisableType), mode, dp, topLevelTypeVariables) {
			continue
		}
		// Eventually, those steps will become unconditional.
		if mode.AllPostponedAtomsShouldBeAnalyzed() || features.CallCompletionRefinementsFor25 {
			// Stage 3: fix variables for parameter types of all postponed arguments.
			for _, a := range dependingOnFunctionType {
				m := CompletionFull
				if features.CallCompletionRefinementsFor25 {
					m = mode
				}
				if next, ok := s.FindNextReadyVariableForParameterType(a.(FunctionLikeAtom), postponed, topLevelType, m, dp); ok && s.fixVariableIfReady(next) {
					continue completion
				}
			}
			// Stage 4: create atoms with revised expected types if needed.
			for _, a := range withRevisableType {
				if s.transformToAtomWithNewFunctionExpectedType(host, a) {
					continue completion
				}
			}
		}
		// Likely unnecessary or even a harmful step (TODO upstream: KT-86043).
		if mode.AllPostponedAtomsShouldBeAnalyzed() {
			// Stage 5: analyze the next ready postponed argument with a revisable expected type.
			if next := findPostponedArgumentWithRevisableExpectedType(withRevisableType); next != nil {
				t.analyze(s, next, false)
				continue
			}
		}
		// Stage 6: fix the next ready type variable with proper constraints.
		if hasVariable && s.fixVariableIfReady(variableForFixation) {
			continue
		}
		// Stage 7: try to complete the call with the builder inference if there are uninferred
		// type variables.
		if s.tryToCompleteWithPCLA(mode, postponed, t) {
			continue
		}
		// Stage 8: analyze remaining CLs and CSR names using the bounds of their expected type
		// variables.
		if mode.AllPostponedAtomsShouldBeAnalyzed() && hasState {
			host.AnalyzeStaticReceiverState(s, state)
			continue
		}
		if mode.FixNotInferredTypeVariablesToErrorType() {
			// Stage 9: report "not enough information" for uninferred type variables.
			s.reportNotEnoughTypeInformation(mode, host, topLevelType, postponed)
		}
		// Stage 10: force analysis of remaining not analyzed postponed arguments and rerun stages
		// if there are.
		if mode.AllPostponedAtomsShouldBeAnalyzed() {
			if remaining, ok := findRemainingNotAnalyzedPostponedArgument(dependingOnFunctionType); ok {
				t.analyze(s, remaining, false)
				continue
			}
		}
		break
	}
}

func (s *System) findFirstVariableForFixationInCall(host CompletionHost, postponed []PostponedAtom, mode CompletionMode, topLevelType sema.TypeId) (VariableForFixation, bool) {
	return s.FindFirstVariableForFixation(s.orderedAllTypeVariables(host), postponed, mode, topLevelType)
}

// tryToCompleteWithPCLA (see docs/fir/pcla.md upstream) analyzes all eligible lambda
// arguments; whether new proper constraints may have appeared.
func (s *System) tryToCompleteWithPCLA(mode CompletionMode, postponed []PostponedAtom, t *lambdaTracker) bool {
	if !mode.AllPostponedAtomsShouldBeAnalyzed() {
		return false
	}
	c := s.Ctx()
	any := false
	for _, a := range postponed {
		if a.Kind() != AtomResolvedLambda {
			continue
		}
		notFixedInput := false
		for _, it := range a.(FunctionLikeAtom).InputTypes() {
			for _, v := range c.ExtractTypeVariables(it) {
				if !s.storage.Fixed.Has(v) {
					notFixedInput = true
				}
			}
		}
		if !notFixedInput {
			continue
		}
		t.analyze(s, a, true)
		any = true
	}
	return any
}

func (s *System) transformToAtomWithNewFunctionExpectedType(host CompletionHost, a PostponedAtom) bool {
	r := a.(RevisableAtom)
	revised := r.RevisedExpectedType()
	if revised == 0 || !s.Ctx().IsSomeFunctionType(revised) {
		return false
	}
	switch a.Kind() {
	case AtomResolvedCallableReference:
		return false
	case AtomLambdaWithTypeVariableAsExpectedType:
		host.TransformToResolvedLambda(s, a, revised)
		return true
	}
	panic(fmt.Sprintf("inference: unsupported postponed argument type of %v", a.Kind()))
}

func (s *System) fixVariableIfReady(v VariableForFixation) bool {
	if !s.storage.NotFixed.Has(v.Variable) {
		panic("inference: variable for fixation is not a not fixed variable")
	}
	if !v.IsReady() {
		return false
	}
	s.FixVariableWithResultType(v.Variable)
	return true
}

func (s *System) analyzeContextSensitiveResolutionAlternatives(postponed []PostponedAtom, t *lambdaTracker) bool {
	if !t.host.IsIDEMode() {
		return false
	}
	was := false
	for _, a := range postponed {
		if a.Kind() == AtomContextSensitiveAlternativeForQualifier {
			t.host.AnalyzeContextSensitiveAlternative(s, a)
			was = true
		}
	}
	return was
}

func (s *System) reportNotEnoughTypeInformation(mode CompletionMode, host CompletionHost, topLevelType sema.TypeId, postponed []PostponedAtom) {
	for {
		v, ok := s.findFirstVariableForFixationInCall(host, postponed, mode, topLevelType)
		if !ok {
			return
		}
		if v.IsReady() {
			panic("inference: at this stage there should be no remaining variables with proper constraints")
		}
		s.processVariableWhenNotEnoughInformation(v.Variable, host)
	}
}

func (s *System) processVariableWhenNotEnoughInformation(v sema.TypeVarId, host CompletionHost) {
	atom, ok := host.FindStatementOfFirstAtomWithVariable(v)
	if !ok {
		atom, ok = host.FirstTopLevelAtomExpression()
	}
	if ok {
		s.AddError(&ConstraintSystemError{Kind: ErrNotEnoughInformationForTypeParameter, TypeVariable: v, ResolvedAtom: atom,
			CouldBeResolvedWithUnrestrictedBuilderInference: s.couldBeResolvedWithUnrestrictedBuilderInference})
	}
	d := v.Data()
	var result sema.TypeId
	switch d.Kind {
	case sema.TypeVarTypeParameterBased:
		// ConeCannotInferTypeParameterType, isUninferredParameter = true
		result = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrUninferred, Param: d.OriginalTypeParameter})
	case sema.TypeVarLambdaParameterType:
		// createCannotInferErrorType(typeParameterSymbol = null): ConeCannotInferValueParameterType
		// without a parameter, reported on the lambda parameter that gets this type.
		result = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferValueParameterType})
	default:
		result = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Cannot infer type variable " + d.DebugName.String()})
	}
	s.FixVariable(v, result, FixVariablePosition(v))
}

// orderedAllTypeVariables is getOrderedAllTypeVariables(topLevelAtoms): distinct not fixed
// variables in call tree order.
func (s *System) orderedAllTypeVariables(host CompletionHost) []sema.TypeVarId {
	result := make([]sema.TypeVarId, 0, s.storage.NotFixed.Len())
	for _, v := range host.OrderedTypeVariables() {
		if s.storage.NotFixed.Has(v) {
			result = pushDistinct(result, v)
		}
	}
	return result
}

// FixVariableWithResultType is ConstraintSystemCompleter.fixVariable(c, variableWithConstraints).
func (s *System) FixVariableWithResultType(v sema.TypeVarId) {
	s.FixVariable(v, s.FindResultType(v, UnknownDirection), FixVariablePosition(v))
}
