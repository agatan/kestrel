package inference

// Port of PostponedArgumentInputTypesResolver.kt via
// crates/kestrel_resolve/src/inference/postponed_input_types.rs (the K1-only
// fixNextReadyVariableForParameterTypeIfNeeded is omitted). Parameter type lists use 0 for a
// null type.

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// TypeWithKind is PostponedArgumentInputTypesResolver.TypeWithKind (Type 0: null).
type TypeWithKind struct {
	Type      sema.TypeId
	Direction ConstraintKind
}

// parameterTypesInfo is ParameterTypesInfo.
type parameterTypesInfo struct {
	parametersFromDeclaration                 []sema.TypeId
	hasParametersFromDeclaration              bool
	parametersFromDeclarationOfRelatedLambdas [][]sema.TypeId
	parametersFromConstraints                 [][]TypeWithKind
	annotations                               *sema.Attrs
	isExtensionFunction                       bool
	contextParameterCount                     int
	functionTypeKind                          sema.FunctionTypeKind
	isNullable                                bool
}

func pushDistinctList[T comparable](v [][]T, x []T) [][]T {
	for _, y := range v {
		if slices.Equal(x, y) {
			return v
		}
	}
	return append(v, x)
}

func pushDistinct[T comparable](v []T, x T) []T {
	if slices.Contains(v, x) {
		return v
	}
	return append(v, x)
}

func (s *System) expectedTypeVariable(a PostponedAtom) (sema.TypeVarId, bool) {
	et := a.ExpectedType()
	if et == 0 {
		return 0, false
	}
	return s.myTypeVariable(s.Ctx().TypeConstructor(et))
}

// findFunctionalTypesInConstraints is VariableWithConstraints.findFunctionalTypesInConstraints.
func (s *System) findFunctionalTypesInConstraints(v sema.TypeVarId, dp *DependencyProvider) []TypeWithKind {
	c := s.Ctx()
	dependent := slices.Clone(dp.ShallowlyDependentVariables(v))
	dependent = pushDistinct(dependent, v)
	var result []TypeWithKind
	for _, t := range dependent {
		vwc, ok := s.storage.NotFixed.Get(t)
		if !ok {
			continue
		}
		for _, constraint := range vwc.Constraints().Items {
			if c.IsBuiltinFunctionTypeOrSubtype(constraint.Type) {
				result = append(result, TypeWithKind{c.GetFunctionTypeFromSupertypes(constraint.Type), constraint.Kind})
			}
		}
	}
	return result
}

func (s *System) extractParameterTypesInfo(argument RevisableAtom, postponed []RevisableAtom, dp *DependencyProvider) (*parameterTypesInfo, bool) {
	c := s.Ctx()
	v, ok := s.expectedTypeVariable(argument)
	if !ok {
		return nil, false
	}
	fromConstraints := s.findFunctionalTypesInConstraints(v, dp)
	// No functional expected type is created for further error reporting about a different
	// number of arguments.
	var counts []int
	for _, t := range fromConstraints {
		counts = pushDistinct(counts, c.ArgumentsCount(t.Type))
	}
	if len(counts) > 1 {
		return nil, false
	}
	var fromDeclaration []sema.TypeId
	hasFromDeclaration := false
	if l, ok := argument.(LambdaWithTypeVariableAsExpectedType); ok {
		fromDeclaration, hasFromDeclaration = l.ParameterTypesFromDeclaration()
	}
	var parametersFromConstraints [][]TypeWithKind
	for _, t := range fromConstraints {
		// The opposite kind: lambda parameters are contravariant.
		var params []TypeWithKind
		for _, it := range c.ExtractArgumentsForFunctionTypeOrSubtype(t.Type) {
			params = append(params, TypeWithKind{it, t.Direction.Opposite()})
		}
		parametersFromConstraints = pushDistinctList(parametersFromConstraints, params)
	}
	var annotations *sema.Attrs
	for i, t := range fromConstraints {
		a := ts.Attributes(t.Type)
		if i == 0 {
			annotations = &a
		} else {
			r := ts.AddAttrs(annotations, &a)
			annotations = &r
		}
	}
	if annotations != nil && annotations.IsEmpty() {
		annotations = nil
	}
	extensionInConstraints, contextCountFromConstraints := false, 0
	for _, t := range fromConstraints {
		extensionInConstraints = extensionInConstraints || c.IsExtensionFunctionType(t.Type)
		contextCountFromConstraints = max(contextCountFromConstraints, c.ContextParameterCount(t.Type))
	}
	// An extension function flag can only come from a declaration of an anonymous function:
	// select({ this + it }, fun Int.(x: Int) = 10).
	related := s.computeParameterInfoFromRelatedLambdas(argument, postponed, dp, extensionInConstraints, contextCountFromConstraints,
		parametersFromConstraints, fromDeclaration, hasFromDeclaration)
	kind, hasKind := sema.FunctionKind, false
	isNullable := false
	if len(fromConstraints) != 0 {
		isNullable = true
		for _, f := range fromConstraints {
			if !hasKind {
				if k, ok := c.FunctionTypeKindOf(f.Type); ok && k != sema.FunctionKind && k != sema.KFunctionKind {
					kind, hasKind = k, true
				}
			}
			if isNullable && !c.IsMarkedNullable(f.Type) {
				isNullable = false
			}
			if hasKind && !isNullable {
				break
			}
		}
	}
	if !hasKind && related.isAnyArgumentSuspend {
		kind, hasKind = sema.SuspendFunctionKind, true
	}
	isExtension := related.isThereExtensionFunctionAmongRelatedLambdas || extensionInConstraints
	contextCount := max(contextCountFromConstraints, related.contextParameterCountFromFunctionExpression)
	extra := contextCount
	if isExtension {
		extra++
	}
	if hasFromDeclaration && argument.IsLambda() && extra > 0 && len(fromDeclaration)+extra == related.maxParameterCount {
		fromDeclaration = append(make([]sema.TypeId, extra), fromDeclaration...)
	}
	return &parameterTypesInfo{parametersFromDeclaration: fromDeclaration, hasParametersFromDeclaration: hasFromDeclaration,
		parametersFromDeclarationOfRelatedLambdas: related.parameterTypesFromDeclarationOfRelatedLambdas, parametersFromConstraints: parametersFromConstraints,
		annotations: annotations, isExtensionFunction: isExtension, contextParameterCount: contextCount, functionTypeKind: kind, isNullable: isNullable}, true
}

// parameterInfoFromRelatedLambdas is ParameterInfoFromRelatedLambdas.
type parameterInfoFromRelatedLambdas struct {
	// parameterTypesFromDeclarationOfRelatedLambdas: lists of known parameter types (aligned
	// with a null prefix for absent extension receivers).
	parameterTypesFromDeclarationOfRelatedLambdas [][]sema.TypeId
	isThereExtensionFunctionAmongRelatedLambdas   bool
	contextParameterCountFromFunctionExpression   int
	maxParameterCount                             int
	isAnyArgumentSuspend                          bool
}

func (s *System) computeParameterInfoFromRelatedLambdas(argument RevisableAtom, postponed []RevisableAtom, dp *DependencyProvider,
	extensionInConstraints bool, contextParameterCount int, fromConstraints [][]TypeWithKind, fromDeclaration []sema.TypeId, hasFromDeclaration bool) parameterInfoFromRelatedLambdas {
	c := s.Ctx()
	anyWithReceiver, contextFromFunctionExpression, anySuspend := false, 0, false
	type declared struct {
		types    []sema.TypeId
		isLambda bool
	}
	var fromRelated []declared
	if et := argument.ExpectedType(); et != 0 {
		etc := c.TypeConstructor(et)
		for _, another := range postponed {
			if another == argument {
				continue
			}
			lambda, ok := another.(LambdaWithTypeVariableAsExpectedType)
			if !ok {
				continue
			}
			aet := another.ExpectedType()
			if aet == 0 {
				continue
			}
			atc := c.TypeConstructor(aet)
			var dependent bool
			if a, ok := asTypeVariable(etc); ok {
				if b, ok := asTypeVariable(atc); ok {
					dependent = dp.AreVariablesDependentShallowly(a, b)
				} else {
					dependent = etc == atc
				}
			} else {
				dependent = etc == atc
			}
			if !dependent {
				continue
			}
			anyWithReceiver = anyWithReceiver || another.IsFunctionExpressionWithReceiver()
			if n := another.ContextParameterCountOfFunctionExpression(); n > 0 {
				contextFromFunctionExpression = n
			}
			anySuspend = anySuspend || another.IsSuspend()
			if p, ok := lambda.ParameterTypesFromDeclaration(); ok {
				fromRelated = append(fromRelated, declared{p, another.IsLambda()})
			}
		}
	}
	maxCount := 0
	for _, it := range fromConstraints {
		maxCount = max(maxCount, len(it))
	}
	for _, it := range fromRelated {
		maxCount = max(maxCount, len(it.types))
	}
	if hasFromDeclaration {
		maxCount = max(maxCount, len(fromDeclaration))
	}
	extra := max(contextParameterCount, contextFromFunctionExpression)
	if extensionInConstraints || anyWithReceiver {
		extra++
	}
	var declaredTypes [][]sema.TypeId
	for _, d := range fromRelated {
		aligned := d.types
		if d.isLambda && extra > 0 && len(d.types)+extra == maxCount {
			aligned = append(make([]sema.TypeId, extra), d.types...)
		}
		declaredTypes = pushDistinctList(declaredTypes, aligned)
	}
	return parameterInfoFromRelatedLambdas{declaredTypes, anyWithReceiver, contextFromFunctionExpression, maxCount, anySuspend}
}

func isLambdaAtom(a RevisableAtom) bool {
	_, ok := a.(LambdaWithTypeVariableAsExpectedType)
	return ok
}

func (s *System) createTypeVariableForReturnType(argument RevisableAtom) sema.TypeVarId {
	var v sema.TypeVarId
	if isLambdaAtom(argument) {
		v = createTypeVariableForLambdaReturnType()
	} else {
		v = createTypeVariableForCallableReferenceReturnType()
	}
	s.RegisterVariable(v)
	return v
}

func (s *System) createTypeVariableForParameterType(argument RevisableAtom, index int) sema.TypeVarId {
	var v sema.TypeVarId
	if isLambdaAtom(argument) {
		v = createTypeVariableForLambdaParameterType(index)
	} else {
		v = createTypeVariableForCallableReferenceParameterType(index)
	}
	s.RegisterVariable(v)
	return v
}

// createTypeVariablesForParameters (parameter type entries with Type 0 are null).
func (s *System) createTypeVariablesForParameters(argument RevisableAtom, parameterTypes [][]TypeWithKind) []sema.TypeVarId {
	if len(parameterTypes) == 0 {
		return nil
	}
	c := s.Ctx()
	result := make([]sema.TypeVarId, 0, len(parameterTypes[0]))
	for index := range parameterTypes[0] {
		v := s.createTypeVariableForParameterType(argument, index)
		def := c.TypeVariableDefaultType(v)
		for _, types := range parameterTypes {
			if s.storage.Fixed.Has(v) {
				break
			}
			if index >= len(types) || types[index].Type == 0 {
				continue
			}
			t := types[index]
			position := argument.CreateArgumentConstraintPosition()
			switch t.Direction {
			case Equality:
				s.AddEqualityConstraint(def, t.Type, position)
			case Upper:
				s.AddSubtypeConstraint(def, t.Type, position)
			case Lower:
				s.AddSubtypeConstraint(t.Type, def, position)
			}
		}
		result = append(result, v)
	}
	return result
}

func (s *System) computeResultingFunctionalConstructor(argument RevisableAtom, parametersNumber int, kind sema.FunctionTypeKind) ts.TypeConstructor {
	c := s.Ctx()
	et := argument.ExpectedType()
	if et == 0 {
		panic("inference: postponed argument's expected type must not be null")
	}
	if isLambdaAtom(argument) {
		return c.GetNonReflectFunctionTypeConstructor(parametersNumber, kind)
	}
	v, ok := asTypeVariable(c.TypeConstructor(et))
	if !ok {
		panic("inference: expected type variable: " + sema.RenderType(et))
	}
	computed := s.FindResultType(v, ToSupertype)
	// KFunction<...>/Function<...> types are avoided.
	if c.IsBuiltinFunctionTypeOrSubtype(computed) && c.ArgumentsCount(computed) > 1 {
		return c.TypeConstructor(computed)
	}
	return c.GetReflectFunctionTypeConstructor(parametersNumber, kind)
}

func computeTypeVariablePathInsideGivenType(c ts.Context, t sema.TypeId, target ts.TypeConstructor, path []PathElement) ([]PathElement, bool) {
	tc := c.TypeConstructor(t)
	if tc == target {
		return []PathElement{}, true
	}
	for i := range c.ArgumentsCount(t) {
		at, ok := c.GetArgument(t, i).TypeOrNone()
		if !ok {
			continue
		}
		if c.TypeConstructor(at) == target {
			return append(slices.Clone(path), PathElement{tc, i}), true
		}
		if c.ArgumentsCount(at) != 0 {
			if r, ok := computeTypeVariablePathInsideGivenType(c, at, target, append(path, PathElement{tc, i})); ok {
				return r, true
			}
		}
	}
	return nil, false
}

// selectFirstRelatedVariable: upstream's getDeeplyDependentVariables(v).orEmpty() +
// getShallowlyDependentVariables(v) adds the nullable set as one element (Set<T>.plus(element)
// with T := Any?), so only the deep dependencies count.
func (s *System) selectFirstRelatedVariable(vars []sema.TypeVarId, target sema.TypeVarId, dp *DependencyProvider) (sema.TypeVarId, bool) {
	deep := dp.DeeplyDependentVariables(target)
	for _, it := range vars {
		if slices.Contains(deep, it) && s.storage.NotFixed.Has(it) {
			return it, true
		}
	}
	return 0, false
}

func (s *System) buildNewFunctionalExpectedType(argument RevisableAtom, info *parameterTypesInfo, dp *DependencyProvider, topLevelTypeVariables []sema.TypeVarId) (sema.TypeId, bool) {
	c := s.Ctx()
	et := argument.ExpectedType()
	if et == 0 {
		return 0, false
	}
	etc := c.TypeConstructor(et)
	expectedVariable, ok := asTypeVariable(etc)
	if !ok || !s.storage.NotFixed.Has(expectedVariable) {
		return 0, false
	}
	related, hasRelated := s.selectFirstRelatedVariable(topLevelTypeVariables, expectedVariable, dp)
	var path []PathElement
	hasPath := false
	if hasRelated {
		vwc, _ := s.storage.NotFixed.Get(related)
		var types []sema.TypeId
		for _, it := range vwc.Constraints().Items {
			types = pushDistinct(types, it.Type)
		}
		for _, t := range types {
			if c.Contains(t, func(it sema.TypeId) bool { return c.TypeConstructor(it) == etc }) {
				path, hasPath = computeTypeVariablePathInsideGivenType(c, t, etc, nil)
				break
			}
		}
	}
	if hasPath && hasRelated {
		// The cache of functional types by paths from a top level type variable.
		if t, ok := s.BuiltFunctionalExpectedTypeForPostponedArgumentByPath(related, path); ok {
			return t, true
		}
	} else if t, ok := s.BuiltFunctionalExpectedTypeForPostponedArgument(expectedVariable); ok {
		// The cache of functional types by expected types.
		return t, true
	}
	fromConstraints := info.parametersFromConstraints
	// null for the extension parameter has been added in a different place already.
	fromDeclaration := info.parametersFromDeclaration
	allSpecified := info.hasParametersFromDeclaration && len(fromDeclaration) != 0 && !slices.Contains(fromDeclaration, 0)
	declarations := slices.Clone(info.parametersFromDeclarationOfRelatedLambdas)
	if info.hasParametersFromDeclaration {
		declarations = pushDistinctList(declarations, fromDeclaration)
	}
	// No synthetic functional type is created if all lambda parameter types are explicit.
	if allSpecified && !info.isExtensionFunction && !argument.IsFunctionExpression() && info.contextParameterCount == 0 && info.functionTypeKind == sema.FunctionKind {
		return 0, false
	}
	// A set: lists from constraints and from declarations are deduplicated together.
	var all [][]TypeWithKind
	for _, ps := range fromConstraints {
		all = pushDistinctList(all, ps)
	}
	for _, ps := range declarations {
		l := make([]TypeWithKind, len(ps))
		for i, t := range ps {
			if t != 0 {
				l[i] = TypeWithKind{t, Upper}
			}
		}
		all = pushDistinctList(all, l)
	}
	if len(all) == 0 && info.functionTypeKind == sema.FunctionKind {
		return 0, false
	}
	parameterVariables := s.createTypeVariablesForParameters(argument, all)
	returnVariable := s.createTypeVariableForReturnType(argument)
	argument.AddRegisteredTypeVariables(append(slices.Clone(parameterVariables), returnVariable))
	constructor := s.computeResultingFunctionalConstructor(argument, len(parameterVariables), info.functionTypeKind)
	sameNumber := info.hasParametersFromDeclaration && len(fromDeclaration) != 0 && len(fromConstraints) != 0 && len(fromDeclaration) == len(fromConstraints[0])
	// An extension function is not considered further with an explicitly specified receiver as
	// a value parameter (only if all parameter types are specified):
	// val x: String.() -> Int = id { x: String -> 42 }
	discriminateExtension := info.isExtensionFunction && allSpecified && sameNumber
	args := make([]sema.Projection, 0, len(parameterVariables)+1)
	for _, v := range parameterVariables {
		args = append(args, sema.InvariantOf(c.TypeVariableDefaultType(v)))
	}
	args = append(args, sema.InvariantOf(c.TypeVariableDefaultType(returnVariable)))
	// An extension function annotation is added for anonymous functions with an explicit
	// receiver: val x = id(fun String.() = this).
	isExtension := info.isExtensionFunction
	switch {
	case discriminateExtension:
		isExtension = false
	case argument.IsFunctionExpressionWithReceiver():
		isExtension = true
	}
	contextCount := max(info.contextParameterCount, argument.ContextParameterCountOfFunctionExpression())
	if contextCount > 255 {
		panic("inference: context parameter count out of range")
	}
	newExpected := c.CreateSimpleType(constructor, args, info.isNullable, isExtension, uint8(contextCount), info.annotations)
	s.AddSubtypeConstraint(newExpected, et, argument.CreateArgumentConstraintPosition())
	if hasPath && hasRelated {
		s.PutBuiltFunctionalExpectedTypeForPostponedArgumentByPath(related, path, newExpected)
	} else {
		s.PutBuiltFunctionalExpectedTypeForPostponedArgument(expectedVariable, newExpected)
	}
	return newExpected, true
}

// CollectParameterTypesAndBuildNewExpectedTypes is collectParameterTypesAndBuildNewExpectedTypes.
func (s *System) CollectParameterTypesAndBuildNewExpectedTypes(postponed []RevisableAtom, mode CompletionMode, dp *DependencyProvider, topLevelTypeVariables []sema.TypeVarId) bool {
	// Parameter types from declarations can be collected in any mode: they don't change.
	for _, a := range postponed {
		l, ok := a.(LambdaWithTypeVariableAsExpectedType)
		if !ok {
			continue
		}
		if _, ok := l.ParameterTypesFromDeclaration(); ok {
			continue
		}
		l.UpdateParameterTypesFromDeclaration(l.ExtractLambdaParameterTypesFromDeclaration())
	}
	for _, a := range postponed {
		// In partial mode new functional expected types are only built for anonymous functions:
		// more exact types can't appear from constraints in full mode.
		if mode == CompletionPartial && !a.IsFunctionExpression() {
			continue
		}
		if a.RevisedExpectedType() != 0 {
			continue
		}
		info, ok := s.extractParameterTypesInfo(a, postponed, dp)
		if !ok {
			continue
		}
		t, ok := s.buildNewFunctionalExpectedType(a, info, dp, topLevelTypeVariables)
		if !ok {
			continue
		}
		a.ReviseExpectedType(t)
		return true
	}
	return false
}

func (s *System) allDeeplyRelatedTypeVariables(t sema.TypeId, dp *DependencyProvider, collector []sema.TypeVarId) []sema.TypeVarId {
	c := s.Ctx()
	if v, ok := asTypeVariable(c.TypeConstructor(t)); ok {
		collector = pushDistinct(collector, v)
		for _, r := range dp.DeeplyDependentVariables(v) {
			collector = pushDistinct(collector, r)
		}
		return collector
	}
	if c.ArgumentsCount(t) > 0 {
		for _, a := range c.LowerBoundIfFlexible(t).TypeArguments() {
			if at, ok := a.TypeOrNone(); ok {
				collector = s.allDeeplyRelatedTypeVariables(at, dp, collector)
			}
		}
	}
	return collector
}

// FindNextReadyVariableForParameterType is findNextReadyVariableForParameterType.
func (s *System) FindNextReadyVariableForParameterType(argument FunctionLikeAtom, postponed []PostponedAtom, topLevelType sema.TypeId, mode CompletionMode, dp *DependencyProvider) (VariableForFixation, bool) {
	c := s.Ctx()
	et, ok := s.expectedFunctionType(argument)
	if !ok {
		return VariableForFixation{}, false
	}
	lexicographic := s.Components.Features.LexicographicVariableReadinessCalculation
	if r, ok := argument.(RevisableAtom); ok && lexicographic {
		if isLambdaAtom(r) || !r.NeedsResolution() {
			return VariableForFixation{}, false
		}
	}
	var types []sema.TypeId
	if lexicographic {
		types = argument.InputTypes()
	} else {
		types = c.ExtractArgumentsForFunctionTypeOrSubtype(et)
	}
	outer := s.outerTypeVariables()
	var related []sema.TypeVarId
	for _, t := range types {
		related = append(related, s.allDeeplyRelatedTypeVariables(t, dp, nil)...)
	}
	related = slices.DeleteFunc(related, func(v sema.TypeVarId) bool { return has(outer, v) })
	return s.FindFirstVariableForFixation(related, postponed, mode, topLevelType)
}

// expectedFunctionType is PostponedResolvedAtomMarker.expectedFunctionType().
func (s *System) expectedFunctionType(a FunctionLikeAtom) (sema.TypeId, bool) {
	et := sema.TypeId(0)
	if r, ok := a.(RevisableAtom); ok {
		et = r.RevisedExpectedType()
	}
	if et == 0 {
		et = a.ExpectedType()
	}
	if et == 0 || !s.Ctx().IsSomeFunctionType(et) {
		return 0, false
	}
	return et, true
}
