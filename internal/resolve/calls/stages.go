package calls

// Port of ResolutionStageRunner.kt, ResolutionStages.kt, TypeArgumentMapping.kt and
// CreateFreshTypeVariableSubstitutorStage.kt via crates/kestrel_resolve/src/calls/stages/mod.rs.
// Upstream stages are suspend functions resumed by the runner; a stage suspends only through
// sink.yieldIfNeed() when the candidate became unsuccessful and the runner stops on the first
// error, and a later run restarts after the suspended stage (passedStages was incremented).
// Here a stage returns false at those points, which has the same effect.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// Stage is a resolution stage (ResolutionStage objects).
type Stage uint8

const (
	StageCheckHiddenDeclaration Stage = iota
	StageCheckVisibility
	StageDiscriminateSyntheticAndForbiddenProperties
	StageNoTypeArguments
	StageMapTypeArguments
	StageInitializeEmptyArgumentMap
	StageMapArguments
	StageCreateFreshTypeVariableSubstitutor
	StageCollectTypeVariableUsagesInfo
	StageCheckDispatchReceiver
	StageCheckExtensionReceiver
	StageCheckArguments
	StageCheckContextArguments
	StageCheckShadowedImplicits
	StageCheckCallModifiers
	StageEagerResolveOfCallableReferences
	StageEagerResolveOfCollectionLiteral
	StageEagerResolveOfContextSensitiveSimpleName
	StageCheckLowPriorityInOverloadResolution
	StageProcessDynamicExtensionAnnotation
	StageLowerPriorityIfDynamic
	StageConstraintSystemForks
	StageCheckIncompatibleTypeVariableUpperBounds
	StageTypeParameterAsCallable
	StageTypeVariablesInExplicitReceivers
	StageInferThrowableTypeParameterToUpperBound
	StageCheckLambdaAgainstTypeVariableContradiction
	StageCheckCallableReferenceExpectedType
)

// ProcessCandidate is ResolutionStageRunner.processCandidate(candidate, context,
// stopOnFirstError, runAdditionalStages).
func ProcessCandidate(h Host, c *Candidate, stopOnFirstError, runAdditionalStages bool) inference.CandidateApplicability {
	sink := h.Arena().sink()
	sink.Candidate, sink.StopOnFirstError = c, stopOnFirstError
	seq := c.CallInfo.CallKind.ResolutionSequence()
	if runAdditionalStages {
		seq = c.CallInfo.CallKind.ResolutionSequenceWithAdditionalStages()
	}
	for c.PassedStages < len(seq) {
		stage := seq[c.PassedStages]
		c.PassedStages++
		// The argument pre-check runs before the constraint system is built: the stages from here
		// to CheckArguments only decide how the candidate fails (see fastRejects).
		if stage == StageCreateFreshTypeVariableSubstitutor && stopOnFirstError && c.CallInfo.fastRejects != nil && !c.CallInfo.fastRejects.done &&
			checksArgumentsAfterSubstitutor(c.CallInfo.CallKind) && certainArgumentMismatch(h, c) {
			c.PassedStages--
			c.CallInfo.fastRejects.reject(c, sink)
			break
		}
		if !runStage(stage, h, c, sink) {
			break
		}
	}
	return c.LowestApplicability()
}

// FullyProcessCandidate is fullyProcessCandidate: all stages without stopping on errors.
func FullyProcessCandidate(h Host, c *Candidate) inference.CandidateApplicability {
	return ProcessCandidate(h, c, false, false)
}

func runStage(stage Stage, h Host, c *Candidate, sink *CheckerSink) bool {
	switch stage {
	case StageCheckHiddenDeclaration:
		return checkHiddenDeclaration(h, c, sink)
	case StageCheckVisibility:
		return checkVisibility(h, c, sink)
	case StageDiscriminateSyntheticAndForbiddenProperties:
		if s := c.Symbol(); s.Kind == SymbolCallable {
			if s.Callable.Kind() == sema.CallableSyntheticProperty {
				sink.ReportDiagnostic(Diagnostic(DResolvedWithSynthetic))
			}
			if s.Callable.Kind() == sema.CallableEnumEntry && s.Callable.Name().String() == "entries" && c.Session.Supports(ts.ForbidEnumEntryNamedEntries) {
				sink.ReportDiagnostic(Diagnostic(DResolvedWithLowPriority))
			}
		}
		return true
	case StageNoTypeArguments:
		c.TypeArgumentMapping = TypeArgumentMapping{}
		if len(c.CallInfo.TypeArguments) != 0 {
			return sink.YieldDiagnostic(Diagnostic(DInapplicableCandidate))
		}
		return true
	case StageMapTypeArguments:
		return mapTypeArguments(h, c, sink)
	case StageInitializeEmptyArgumentMap:
		c.InitializeArgumentMapping(nil, nil)
		return true
	case StageMapArguments:
		return mapArgumentsStage(h, c, sink)
	case StageCreateFreshTypeVariableSubstitutor:
		return createFreshTypeVariableSubstitutor(h, c, sink)
	case StageCollectTypeVariableUsagesInfo:
		return collectTypeVariableUsagesInfo(h, c)
	case StageCheckDispatchReceiver:
		return checkDispatchReceiver(h, c, sink)
	case StageCheckExtensionReceiver:
		return checkExtensionReceiver(h, c, sink)
	case StageCheckArguments:
		return checkArguments(h, c, sink)
	case StageCheckContextArguments:
		return checkContextArguments(h, c, sink)
	case StageCheckShadowedImplicits:
		return checkShadowedImplicits(h, c, sink)
	case StageCheckCallModifiers:
		checkCallModifiers(c, sink)
		return true
	case StageEagerResolveOfCallableReferences:
		return eagerResolveOfCallableReferences(h, c, sink)
	case StageEagerResolveOfCollectionLiteral, StageEagerResolveOfContextSensitiveSimpleName:
		return true
	case StageCheckLowPriorityInOverloadResolution:
		if s := c.Symbol(); s.Kind == SymbolCallable {
			switch s.Callable.Kind() {
			case sema.CallableFunction, sema.CallableProperty, sema.CallableConstructor:
				if hasLowPriorityAnnotation(s.Callable) {
					sink.ReportDiagnostic(Diagnostic(DResolvedWithLowPriority))
				}
			}
		}
		return true
	case StageProcessDynamicExtensionAnnotation:
		processDynamicExtensionAnnotation(h, c)
		return true
	case StageLowerPriorityIfDynamic:
		if isDynamicScopeCandidate(c) {
			c.AddDiagnostic(Diagnostic(DLowerPriorityForDynamic))
		} else if c.CallInfo.IsImplicitInvoke() {
			if r := c.CallInfo.ExplicitReceiver; r != nil && !r.IsStub && ts.IsDynamic(h.ResolvedType(r.Expr)) {
				c.AddDiagnostic(Diagnostic(DLowerPriorityForDynamic))
			}
		}
		return true
	case StageConstraintSystemForks:
		constraintSystemForks(c, sink)
		return true
	case StageCheckIncompatibleTypeVariableUpperBounds:
		return checkIncompatibleTypeVariableUpperBounds(c, sink)
	case StageTypeParameterAsCallable:
		if s := c.Symbol(); s.Kind == SymbolTypeParameter && !(c.CallInfo.IsUsedAsGetClassReceiver && s.Param.Data().IsReified) {
			return sink.YieldDiagnostic(Diagnostic(DTypeParameterAsExpression))
		}
		return true
	case StageTypeVariablesInExplicitReceivers:
		typeVariablesInExplicitReceivers(h, c, sink)
		return true
	case StageInferThrowableTypeParameterToUpperBound:
		// LanguageFeature.InferThrowableTypeParameterToUpperBound is not enabled by any language
		// version.
		return true
	case StageCheckLambdaAgainstTypeVariableContradiction:
		return checkLambdaAgainstTypeVariableContradiction(h, c, sink)
	case StageCheckCallableReferenceExpectedType:
		return checkCallableReferenceExpectedType(h, c, sink)
	}
	panic("calls: unknown stage")
}

// ----------------------------------------------------------------------------- simple stages

func apiVersion(h Host) ts.LanguageVersion {
	s := h.Session()
	return s.Resolver.Language(s.SessionId).LanguageVersion
}

// checkHiddenDeclaration is CheckHiddenDeclaration.
func checkHiddenDeclaration(h Host, c *Candidate, sink *CheckerSink) bool {
	api := apiVersion(h)
	switch s := c.Symbol(); s.Kind {
	case SymbolCallable:
		if isDeprecatedHidden(s.Callable, api) || isHiddenForThisCallSite(h, c, s.Callable, sink) {
			return sink.YieldDiagnostic(Diagnostic(DHiddenCandidate))
		}
		// Property accessors' deprecation (getDeprecation(callSite) uses the getter/setter).
		if s.Callable.Kind() == sema.CallableProperty {
			if a, ok := s.Callable.Data().Accessors.Get(); ok {
				accessor := a.Getter
				if c.CallInfo.CallSite.Kind == SiteVariableAssignment {
					accessor = a.Setter
				}
				if accessor != 0 && isDeprecatedHidden(accessor, api) {
					return sink.YieldDiagnostic(Diagnostic(DHiddenCandidate))
				}
			}
		}
	case SymbolClass:
		if (isClassDeprecatedHidden(s.Class, api) || isAliasOfHiddenObject(h, s.Class, api)) && h.Session().Supports(ts.SkipHiddenObjectsInResolution) {
			sink.ReportDiagnostic(Diagnostic(DHiddenCandidate))
		}
	}
	return true
}

// isHiddenForThisCallSite is isHiddenForThisCallSite: members of JVM-mapped classes that Kotlin
// hides (hiddenStatusOfCall), e.g. CharSequence.isEmpty() of JDK 15+. Calls of overrides of
// members hidden in their declaring class (ArrayList.getFirst() of JDK 21) and super calls of
// them stay visible with CallToDeprecatedOverrideOfHidden.
func isHiddenForThisCallSite(h Host, c *Candidate, s sema.CallableSymbol, sink *CheckerSink) bool {
	if s.Kind() == sema.CallableSyntheticProperty && memberscope.IsDeprecatedOverrideOfHidden(s) {
		sink.ReportDiagnostic(Diagnostic(DCallToDeprecatedOverrideOfHidden))
	}
	// fir.dispatchReceiverType == null: not a member (DispatchReceiverType is set on copies only).
	if s.Kind() != sema.CallableFunction || (s.Data().DispatchClass == 0 && s.Data().DispatchReceiverType == 0) {
		return false
	}
	superCall := isSuperCall(h, c)
	if memberscope.HiddenStatusOfCall(s, superCall, false) == memberscope.CallHidden {
		return true
	}
	if c.OriginScope.Kind != OriginTypeScope || !memberscope.MayHideByOverride(s.Name()) {
		return false
	}
	hidden, deprecated := false, false
	if perfcount.On {
		start, sampled := hiddenWalkTime.Start()
		defer func() {
			hiddenWalks.Add(1)
			if hidden || deprecated {
				hiddenWalksFound.Add(1)
			}
			if sampled {
				hiddenWalkTime.Stop(start)
			}
		}()
	}
	memberscope.ProcessAllOverridden(c.OriginScope.Type, memberscope.OverriddenFunction, s, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		switch memberscope.HiddenStatusOfCall(o, superCall, true) {
		case memberscope.CallVisible:
			return memberscope.Next
		case memberscope.CallHidden:
			hidden = true
		default:
			deprecated = true
		}
		return memberscope.Stop
	})
	if deprecated {
		sink.ReportDiagnostic(Diagnostic(DCallToDeprecatedOverrideOfHidden))
	}
	return hidden
}

// checkVisibility is CheckVisibility.
func checkVisibility(h Host, c *Candidate, sink *CheckerSink) bool {
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return true
	}
	if s.Callable.Kind() == sema.CallableConstructor && s.Callable.Data().DispatchClass != 0 {
		ss := h.Session()
		if class, ok := ss.Resolver.ClassLike(ss.SessionId, s.Callable.Data().DispatchClass); ok && class.Data().Like.Tag == sema.LikeClass && isSingleton(class) {
			if !sink.YieldDiagnostic(Diagnostic(DHiddenCandidate)) {
				return false
			}
		}
	}
	if !isVisible(h, s.Callable, c) || !isTypeAliasOfConstructorVisible(h, s.Callable) {
		return sink.YieldDiagnostic(Diagnostic(DVisibilityError))
	}
	return true
}

// candidateTypeParameters are the type parameters of the candidate's declaration.
func candidateTypeParameters(h Host, c *Candidate) []sema.TypeParamId {
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return nil
	}
	ss := h.Session()
	return typeParametersOf(s.Callable, func(id sema.ClassId) (sema.ClassSymbol, bool) { return ss.Resolver.ClassLike(ss.SessionId, id) })
}

// mapTypeArguments is MapTypeArguments.
func mapTypeArguments(h Host, c *Candidate, sink *CheckerSink) bool {
	args := c.CallInfo.TypeArguments
	params := candidateTypeParameters(h, c)
	if len(args) == 0 {
		rawMember := false
		if s := c.Symbol(); s.Kind == SymbolCallable {
			if t := memberscope.DispatchReceiverType(h.Session().Scopes.Env, s.Callable); t != 0 {
				rawMember = ts.IsRaw(t)
			}
		}
		if rawMember {
			x := h.Session().Ctx
			mapped := make([]TypeArgument, len(params))
			for i, p := range params {
				mapped[i] = TypeArgument{Kind: TypeArgType, Type: x.IntersectTypes(x.GetUpperBounds(p)), Source: sema.SourceNone}
			}
			c.TypeArgumentMapping = TypeArgumentMapping{IsMapped: true, Mapped: mapped}
		} else {
			c.TypeArgumentMapping = TypeArgumentMapping{}
		}
		return true
	}
	desired := len(params)
	if len(args) == desired || c.CallInfo.CallKind == KindDelegatingConstructorCall || isDynamicScopeCandidate(c) {
		c.TypeArgumentMapping = TypeArgumentMapping{IsMapped: true, Mapped: args}
		return true
	}
	c.TypeArgumentMapping = TypeArgumentMapping{IsMapped: true, Mapped: args[:min(desired, len(args))]}
	return sink.YieldDiagnostic(&ResolutionDiagnostic{Kind: DWrongNumberOfTypeArguments, DesiredCount: desired, Symbol: c.Symbol()})
}

// explicitTypeArgumentElement is the ElementRef standing for the index-th explicit type
// argument of a call.
func explicitTypeArgumentElement(index int) inference.ElementRef {
	return elementOf(ExprRef(^uint32(0) - 1 - uint32(index)))
}

// createFreshTypeVariableSubstitutor is CreateFreshTypeVariableSubstitutorStage.
func createFreshTypeVariableSubstitutor(h Host, c *Candidate, sink *CheckerSink) bool {
	params := candidateTypeParameters(h, c)
	if len(params) == 0 {
		c.InitializeSubstitutorAndVariables(memberscope.EmptySubstitutor, nil)
		return true
	}
	ss := h.Session()
	x := ss.Ctx
	fresh := make([]sema.TypeVarId, len(params))
	m := make([]ts.ParamSubstitution, len(params))
	for i, p := range params {
		fresh[i] = inference.NewTypeParameterBasedTypeVariable(p)
		m[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeVariableType(fresh[i], false)}
	}
	toFresh := plainSubstitutor(m)
	cs := c.System()
	for _, v := range fresh {
		cs.RegisterVariable(v)
	}
	// addConstraintsProperly (ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables) and
	// addConstraintsTheOldWay agree for non-type-alias declarations. For a type alias constructor
	// the proper way constrains the arguments of the expanded type by the bounds of the expanded
	// class, so a violating explicit argument makes the candidate inapplicable.
	var constraints [][2]sema.TypeId
	var expanded sema.TypeId
	var expandedClass sema.ClassSymbol
	if s := c.Symbol(); s.Kind == SymbolCallable && ss.Supports(ts.ProperlyCheckUpperBoundsViolationsWhenCreatingFreshVariables) {
		if alias := typeAliasOfConstructor(s.Callable); alias != 0 {
			if e, ok := ss.Resolver.AliasExpansion(alias); ok {
				expanded = x.FullyExpandedType(e)
				if expanded.Kind() == sema.KClass {
					expandedClass, _ = ss.Resolver.ClassLike(ss.SessionId, expanded.ClassId())
				}
			}
		}
	}
	if expandedClass != 0 {
		// typeAliasConstructorInfo.substitutor: the expanded class's parameters by the arguments of
		// the expansion.
		classParameters := expandedClass.Data().TypeParameters
		args := expanded.TypeArguments()
		var ofClass []ts.ParamSubstitution
		for i, p := range classParameters {
			if i < len(args) {
				if t, ok := args[i].TypeOrNone(); ok {
					ofClass = append(ofClass, ts.ParamSubstitution{Param: p, Type: t})
				}
			}
		}
		classSub := plainSubstitutor(ofClass)
		for i, p := range classParameters {
			if i >= len(args) {
				continue
			}
			argument, ok := args[i].TypeOrNone()
			if !ok {
				continue
			}
			for _, b := range x.GetUpperBounds(p) {
				constraints = append(constraints, [2]sema.TypeId{argument, ts.SubstituteOrSelf(classSub, x, b)})
			}
		}
	} else {
		for i, p := range params {
			for _, b := range x.GetUpperBounds(p) {
				constraints = append(constraints, [2]sema.TypeId{sema.TypeVariableType(fresh[i], false), b})
			}
		}
	}
	any := sema.StandardClassIDs().Any
	for _, ab := range constraints {
		argument := ts.SubstituteOrSelf(toFresh, x, ab[0])
		substituted := ts.SubstituteOrSelf(toFresh, x, ab[1])
		l := substituted.LowerBoundIfFlexible()
		redundant := l.Kind() == sema.KClass && l.ClassId() == any && substituted.UpperBoundIfFlexible().IsMarkedNullable()
		if !redundant {
			cs.AddSubtypeConstraint(argument, substituted, inference.Position(inference.PosDeclaredUpperBound))
		}
	}
	c.InitializeSubstitutorAndVariables(toFresh, fresh)
	if c.System().HasContradiction() {
		return sink.YieldDiagnostic(Diagnostic(DInapplicableCandidate))
	}
	if !c.TypeArgumentMapping.IsMapped {
		return true
	}
	arguments := c.TypeArgumentMapping.Mapped
	for i, p := range params {
		v := sema.TypeVariableType(fresh[i], false)
		if i >= len(arguments) {
			continue
		}
		switch a := arguments[i]; a.Kind {
		case TypeArgType:
			t := x.FullyExpandedType(typePreservingFlexibilityWrtTypeVariable(h, a.Type, p))
			c.System().AddEqualityConstraint(v, t, inference.ConstraintPosition{Kind: inference.PosExplicitTypeParameter, Element: explicitTypeArgumentElement(i)})
		case TypeArgStar:
			bound := ts.Standard().NullableAny
			if bs := x.GetUpperBounds(p); len(bs) != 0 {
				bound = bs[0]
			}
			c.System().AddEqualityConstraint(v, bound, inference.Position(inference.PosSimpleConstraintSystem))
		}
	}
	if c.System().HasContradiction() {
		for _, e := range append([]*inference.ConstraintSystemError(nil), c.System().Errors()...) {
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DInferenceError, InferenceError: e})
		}
		return sink.YieldIfNeed()
	}
	return true
}

// typePreservingFlexibilityWrtTypeVariable is getTypePreservingFlexibilityWrtTypeVariable.
func typePreservingFlexibilityWrtTypeVariable(h Host, t sema.TypeId, p sema.TypeParamId) sema.TypeId {
	x := h.Session().Ctx
	if h.Session().Supports(ts.DontMakeExplicitNullableJavaTypeArgumentsFlexible) && x.IsNullableType(t) {
		return t
	}
	if !mayExplicitArgumentBeFlexible(h, p, nil) {
		return t
	}
	var flexible sema.TypeId
	if t.Kind() == sema.KFlexible {
		d := t.Value()
		flexible = sema.FlexibleType(x.WithNullability(d.Lower, false), x.WithNullability(d.Upper, true))
	} else {
		flexible = x.ToTrivialFlexibleType(x.WithNullability(t, false))
	}
	// Before 2.4 a nullable explicit argument is made flexible too: the written type is kept in
	// ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute (TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS).
	if h.Session().Supports(ts.DontMakeExplicitNullableJavaTypeArgumentsFlexible) || !t.IsMarkedNullable() {
		return flexible
	}
	attrs := ts.Attributes(flexible)
	attrs = ts.AddAttrs(&attrs, &sema.Attrs{ExplicitTypeArgument: t, Flags: sema.AttrExplicitTypeArgumentFeature})
	return ts.WithAttributes(flexible, attrs)
}

func mayExplicitArgumentBeFlexible(h Host, p sema.TypeParamId, visited []sema.TypeParamId) bool {
	for _, v := range visited {
		if v == p {
			return false
		}
	}
	visited = append(visited, p)
	for _, b := range h.Session().Ctx.GetUpperBounds(p) {
		switch b.Kind() {
		case sema.KFlexible:
			return true
		case sema.KTypeParameter:
			if mayExplicitArgumentBeFlexible(h, b.Value().Param, visited) {
				return true
			}
		}
	}
	return false
}

// checkCallModifiers is CheckCallModifiers.
func checkCallModifiers(c *Candidate, sink *CheckerSink) {
	origin, ok := c.CallInfo.CallSite.FunctionCallOrigin()
	s := c.Symbol()
	if !ok || s.Kind != SymbolCallable {
		return
	}
	f := s.Callable
	switch f.Kind() {
	case sema.CallableFunction:
		eligibleOperator := isOperator(f) && c.CallInfo.Name == f.Name()
		if origin == hir.OriginInfix && !isInfix(f) {
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DInfixCallOfNonInfixFunction, Function: f})
		} else if (origin == hir.OriginOperator || c.CallInfo.IsImplicitInvoke()) && !eligibleOperator {
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DOperatorCallOfNonOperatorFunction, Function: f})
		}
	case sema.CallableConstructor:
		if origin == hir.OriginOperator {
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DOperatorCallOfConstructor, Function: f})
		}
	}
}

// processDynamicExtensionAnnotation is ProcessDynamicExtensionAnnotation: dynamic types only
// exist on JS.
func processDynamicExtensionAnnotation(h Host, c *Candidate) {
	if isDynamicScopeCandidate(c) {
		return
	}
	r := c.ChosenExtensionReceiver()
	if r == nil {
		return
	}
	argumentIsDynamic := ts.IsDynamic(r.ResolvedType(h))
	parameterIsDynamic := false
	if s := c.Symbol(); s.Kind == SymbolCallable {
		if t := receiverTypeOf(s.Callable); t != 0 {
			parameterIsDynamic = ts.IsDynamic(t)
		}
	}
	if parameterIsDynamic != argumentIsDynamic || parameterIsDynamic {
		c.AddDiagnostic(Diagnostic(DHiddenCandidate))
	}
}

// constraintSystemForks is ConstraintSystemForks.
func constraintSystemForks(c *Candidate, sink *CheckerSink) {
	cs := c.System()
	if cs.HasContradiction() || !cs.AreThereContradictionsInForks() {
		return
	}
	if c.Session.Supports(ts.ConsiderForkPointsWhenCheckingContradictions) {
		panic("calls: this part should only work for obsolete language-version settings")
	}
	cs.ResolveForkPointsConstraints()
	for _, e := range append([]*inference.ConstraintSystemError(nil), cs.Errors()...) {
		sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DInferenceError, InferenceError: e})
	}
}

// checkIncompatibleTypeVariableUpperBounds is CheckIncompatibleTypeVariableUpperBounds.
func checkIncompatibleTypeVariableUpperBounds(c *Candidate, sink *CheckerSink) bool {
	cs := c.System()
	cs.AsConstraintSystemCompleterContext()
	nf := cs.NotFixedTypeVariables()
	for i, v := range nf.Keys() {
		constraints := nf.Values()[i].Constraints().Items
		upper := cs.ExtractUpperTypesToCheckIntersectionEmptiness(constraints)
		hasLower := false
		for _, k := range constraints {
			if k.Kind == inference.Lower {
				hasLower = true
			}
		}
		if len(upper) <= 1 || hasLower {
			continue
		}
		info := cs.EmptyIntersectionTypeKind(upper)
		if info == nil {
			continue
		}
		for _, k := range constraints {
			if k.Kind == inference.Equality && k.Position.From().Kind == inference.PosExplicitTypeParameter {
				return true
			}
		}
		return sink.YieldDiagnostic(&ResolutionDiagnostic{Kind: DInferredEmptyIntersection, IncompatibleTypes: upper, CausingTypes: append([]sema.TypeId(nil), info.CasingTypes...),
			TypeVariable: v, EmptyKind: info.Kind, IsError: info.Kind.IsError(c.Session.Ctx)})
	}
	return true
}

// typeVariablesInExplicitReceivers is TypeVariablesInExplicitReceivers.
func typeVariablesInExplicitReceivers(h Host, c *Candidate, sink *CheckerSink) {
	if isAnyOfDelegateOperators(c.CallInfo.CallSite, c.CallInfo.Name) {
		return
	}
	r := c.CallInfo.ExplicitReceiver
	if r == nil || r.IsStub {
		return
	}
	v, ok := obtainTypeVariable(h.ResolvedType(r.Expr))
	if !ok {
		return
	}
	p := v.Data().OriginalTypeParameter
	if p == 0 {
		return
	}
	sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DTypeVariableAsExplicitReceiver, Expr: r.Expr, TypeParameter: p})
}

func obtainTypeVariable(t sema.TypeId) (sema.TypeVarId, bool) {
	d := t.Value()
	switch t.Kind() {
	case sema.KFlexible, sema.KDefinitelyNotNull:
		return obtainTypeVariable(d.Lower)
	case sema.KTypeVariable:
		return d.Var, true
	case sema.KIntersection:
		for _, x := range d.Types() {
			if v, ok := obtainTypeVariable(x); ok {
				return v, true
			}
		}
	}
	return 0, false
}

// isSuperCall is isSuperCall(): the explicit receiver of the call is `super`.
func isSuperCall(h Host, c *Candidate) bool {
	r := c.CallInfo.ExplicitReceiver
	return r != nil && !r.IsStub && h.ExprKind(r.Expr).Tag == ExprSuperReceiver
}

// isAbstractCallable: modality == ABSTRACT.
func isAbstractCallable(s sema.CallableSymbol) bool {
	st, ok := statusOpt(s)
	return ok && st.Modality == sema.Abstract
}

// isInvokeFromExtensionFunctionType is isInvokeFromExtensionFunctionType.
func isInvokeFromExtensionFunctionType(h Host, c *Candidate) bool {
	if !c.CallInfo.IsImplicitInvoke() {
		return false
	}
	x := h.Session().Ctx
	r := c.DispatchReceiver()
	return r != nil && x.IsExtensionFunctionType(x.FullyExpandedType(r.ResolvedType(h)))
}

// plainSubstitutor is substitutorByMap(map) without interning (the substitutors of candidates
// are unique to them); the empty substitutor for none.
func plainSubstitutor(m []ts.ParamSubstitution) ts.Substitutor {
	if s := ts.CreateSubstitutorByMap(m, false); s != nil {
		return s
	}
	return memberscope.EmptySubstitutor
}

// isDynamicScopeCandidate: candidate.symbol.origin is FirDeclarationOrigin.DynamicScope.
func isDynamicScopeCandidate(c *Candidate) bool {
	s := c.Symbol()
	return s.Kind == SymbolCallable && s.Callable.Data().Origin.IsDynamicScope()
}
