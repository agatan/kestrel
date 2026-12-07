package calls

// Port of FirArgumentsToParametersMapper.kt and the MapArguments stage, via
// crates/kestrel_resolve/src/calls/stages/arguments_mapper.rs. declaresDefaultValue uses ValueParam.HasDefault (filled with the inherited defaults
// of overrides by the symbol layer).

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ResolvedCallArgument is ResolvedCallArgument.
type ResolvedCallArgument struct {
	Kind    ResolvedArgKind
	Simple  *Atom
	Varargs []*Atom
}

// ParameterArgument is an entry of parameterToCallArgumentMap.
type ParameterArgument struct {
	Param    ParamRef
	Argument ResolvedCallArgument
}

// ArgumentMapping is ArgumentMapping.
type ArgumentMapping struct {
	// ParameterToCallArgumentMap is parameterToCallArgumentMap (insertion ordered).
	ParameterToCallArgumentMap []ParameterArgument
	Diagnostics                []*ResolutionDiagnostic
}

// ToArgumentToParameterMapping is toArgumentToParameterMapping().
func (m *ArgumentMapping) ToArgumentToParameterMapping() []ArgumentParam {
	n := 0
	for _, e := range m.ParameterToCallArgumentMap {
		switch e.Argument.Kind {
		case ResolvedArgSimple:
			n++
		case ResolvedArgVararg:
			n += len(e.Argument.Varargs)
		}
	}
	if n == 0 {
		return nil
	}
	out := make([]ArgumentParam, 0, n)
	for _, e := range m.ParameterToCallArgumentMap {
		switch e.Argument.Kind {
		case ResolvedArgSimple:
			out = append(out, ArgumentParam{e.Argument.Simple, e.Param})
		case ResolvedArgVararg:
			for _, a := range e.Argument.Varargs {
				out = append(out, ArgumentParam{a, e.Param})
			}
		}
	}
	return out
}

// NumDefaults is numDefaults().
func (m *ArgumentMapping) NumDefaults() int {
	n := 0
	for _, e := range m.ParameterToCallArgumentMap {
		if e.Argument.Kind == ResolvedArgDefault {
			n++
		}
	}
	return n
}

// mapArgumentsStage is the MapArguments stage.
func mapArgumentsStage(h Host, c *Candidate, sink *CheckerSink) bool {
	s := c.Symbol()
	switch s.Kind {
	case SymbolCallable:
	case SymbolErrorFunction:
		// A FirErrorFunction has no value parameters: every argument is too many (and is still
		// resolved by CheckArguments, without an expected type).
		arguments := make([]*Atom, len(c.CallInfo.Arguments))
		for i := range c.CallInfo.Arguments {
			arguments[i] = createRawAtom(h, &c.CallInfo.Arguments[i])
		}
		c.InitializeArgumentMapping(arguments, nil)
		return true
	default:
		sink.ReportDiagnostic(Diagnostic(DHiddenCandidate))
		return true
	}
	function := s.Callable
	switch function.Kind() {
	case sema.CallableFunction, sema.CallableConstructor, sema.CallablePropertyAccessor, sema.CallableAnonymousFunction:
	default:
		sink.ReportDiagnostic(Diagnostic(DHiddenCandidate))
		return true
	}
	contextCount, hasContext := expectedContextParameterCountForInvoke(h, c, function, sink)
	arguments := make([]*Atom, 0, contextCount+len(c.CallInfo.Arguments))
	if hasContext {
		for range contextCount {
			arguments = append(arguments, leafAtom(AtomExpr{Kind: AtomExprStub, Source: sema.SourceNone}))
		}
		c.ExpectedContextParameterCountForInvoke = contextCount
	}
	// Atoms are re-created for each candidate (postponed sub atoms are per candidate); a plain
	// leaf atom never changes, so the call's own is shared (as by makeFreshCopy).
	if len(c.CallInfo.ArgumentAtoms) != len(c.CallInfo.Arguments) {
		panic("calls: argument atoms out of step with the arguments")
	}
	for i := range c.CallInfo.Arguments {
		if a := c.CallInfo.ArgumentAtoms[i]; a.Kind == AtomSimpleLeaf && a.Wrapper == nil {
			arguments = append(arguments, a)
		} else {
			arguments = append(arguments, createRawAtom(h, &c.CallInfo.Arguments[i]))
		}
	}
	origin, ok := c.CallInfo.CallSite.FunctionCallOrigin()
	operatorCall := ok && origin == hir.OriginOperator
	mapping := MapArguments(h, arguments, function, c.OriginScope, operatorCall, h.Session().Supports(ts.ExplicitContextArguments))
	// unwrapNamedArgumentsForDynamicCall: a dynamic call's named arguments are their values.
	if function.Data().Origin.IsDynamicScope() {
		for i, a := range arguments {
			if a.Wrapper != nil && a.Wrapper.Name != 0 {
				arguments[i] = a.SubAtom
			}
		}
	}
	c.InitializeArgumentMapping(arguments, mapping.ToArgumentToParameterMapping())
	c.NumDefaults = mapping.NumDefaults()
	for _, d := range mapping.Diagnostics {
		sink.ReportDiagnostic(d)
	}
	return sink.YieldIfNeed()
}

// expectedContextParameterCountForInvoke is getExpectedContextParameterTypesForInvoke (only its
// size is used).
func expectedContextParameterCountForInvoke(h Host, c *Candidate, function sema.CallableSymbol, sink *CheckerSink) (int, bool) {
	if !c.CallInfo.IsImplicitInvoke() {
		return 0, false
	}
	d := c.DispatchReceiver()
	if d == nil {
		return 0, false
	}
	x := h.Session().Ctx
	t := x.FullyExpandedType(d.ResolvedType(h))
	if !x.IsSomeFunctionType(t) {
		return 0, false
	}
	n := min(contextParameterNumber(t), len(t.LowerBoundIfFlexible().TypeArguments()))
	if n == 0 {
		return 0, false
	}
	if n+len(c.CallInfo.Arguments) > len(signatureOf(function).ValueParameters) {
		if c.CallInfo.ImplicitInvokeMode == InvokeReceiverAsArgument {
			sink.ReportDiagnostic(Diagnostic(DUnsupportedContextualDeclarationCall))
		}
		return 0, false
	}
	ss := h.Session()
	if ss.Supports(ts.ContextParameters) || ss.Supports(ts.ContextReceivers) {
		return n, true
	}
	return 0, false
}

type mapperState uint8

const (
	statePositionArguments mapperState = iota
	stateVarargPosition
	stateNamedOnlyArguments
)

type namedParam struct {
	name  sema.Name
	param ParamRef
}

type argumentsMapper struct {
	function                sema.CallableSymbol
	signature               *sema.Signature
	originScope             OriginScope
	defaultValueScope       memberscope.TypeScope // nil: none
	isIndexedSetOperator    bool
	lookInContextParameters bool
	state                   mapperState
	currentPositioned       int
	varargArguments         []*Atom
	nameToParameter         []namedParam
	nameToParameterSet      bool
	diagnostics             []*ResolutionDiagnostic
	result                  []ParameterArgument
	forbidden               ForbiddenNamedArgumentsTarget
	hasForbidden            bool
	forbiddenComputed       bool
	// isDynamic: function.origin == FirDeclarationOrigin.DynamicScope.
	isDynamic         bool
	namedDynamicNames []sema.Name
}

// MapArguments is BodyResolveComponents.mapArguments(arguments, function, originScope,
// callSiteIsOperatorCall, lookInContextParameters).
func MapArguments(h Host, arguments []*Atom, function sema.CallableSymbol, originScope OriginScope, operatorCall, lookInContextParameters bool) ArgumentMapping {
	sig := signatureOf(function)
	if len(arguments) == 0 && len(sig.ValueParameters) == 0 {
		return ArgumentMapping{}
	}
	p := argumentsMapper{
		function: function, signature: sig, originScope: originScope,
		defaultValueScope:       defaultValueScope(h, function, originScope),
		isIndexedSetOperator:    operatorCall && function.Kind() == sema.CallableFunction && isOperator(function) && function.Name() == sema.KnownSet && !function.Data().Origin.IsDynamicScope(),
		isDynamic:               function.Data().Origin.IsDynamicScope(),
		lookInContextParameters: lookInContextParameters,
		result:                  make([]ParameterArgument, 0, len(sig.ValueParameters)),
	}
	// Non-lambda arguments are processed in order, then the first trailing lambda; the other
	// trailing lambdas are excess.
	nonLambda := 0
	for _, a := range arguments {
		if !isTrailingLambdaAtom(h, a) {
			nonLambda++
		}
	}
	seen := 0
	var external *Atom
	for _, a := range arguments {
		if isTrailingLambdaAtom(h, a) {
			continue
		}
		seen++
		p.processNonLambdaArgument(a, seen == nonLambda)
	}
	if p.state == stateVarargPosition {
		p.completeVarargPositionArguments()
	}
	for _, a := range arguments {
		if !isTrailingLambdaAtom(h, a) {
			continue
		}
		if external == nil {
			external = a
			p.processExternalArgument(a)
		} else {
			p.diagnostics = append(p.diagnostics, &ResolutionDiagnostic{Kind: DManyLambdaExpressionArguments, Argument: a})
		}
	}
	p.processDefaultsAndRunChecks()
	return ArgumentMapping{ParameterToCallArgumentMap: p.result, Diagnostics: p.diagnostics}
}

func (p *argumentsMapper) get(r ParamRef) *ResolvedCallArgument {
	for i := range p.result {
		if p.result[i].Param == r {
			return &p.result[i].Argument
		}
	}
	return nil
}

func (p *argumentsMapper) put(r ParamRef, a ResolvedCallArgument) {
	if slot := p.get(r); slot != nil {
		*slot = a
		return
	}
	p.result = append(p.result, ParameterArgument{r, a})
}

func (p *argumentsMapper) add(d *ResolutionDiagnostic) { p.diagnostics = append(p.diagnostics, d) }

func (p *argumentsMapper) valueParameterCount() int { return len(p.signature.ValueParameters) }

func (p *argumentsMapper) isVararg(i int) bool {
	return p.signature.ValueParameters[i].VarargElement != 0
}

// forbiddenTarget is forbiddenNamedArgumentsTargetOrNull(originScope).
func (p *argumentsMapper) forbiddenTarget() (ForbiddenNamedArgumentsTarget, bool) {
	if !p.forbiddenComputed {
		p.forbiddenComputed = true
		p.forbidden, p.hasForbidden = forbiddenNamedArgumentsTarget(p.function, p.originScope)
	}
	return p.forbidden, p.hasForbidden
}

func (p *argumentsMapper) processNonLambdaArgument(a *Atom, isLast bool) {
	if a.Wrapper == nil || a.Wrapper.Name == 0 {
		if p.state == stateVarargPosition && p.isIndexedSetOperator && isLast {
			p.completeVarargPositionArguments()
		}
		p.processPositionArgument(a, isLast)
		return
	}
	if p.isDynamic {
		// A named argument of a dynamic call is positioned; a name may be used once.
		p.processPositionArgument(a.SubAtom, isLast)
		if slices.Contains(p.namedDynamicNames, a.Wrapper.Name) {
			p.add(&ResolutionDiagnostic{Kind: DArgumentPassedTwice, Argument: a})
		} else {
			p.namedDynamicNames = append(p.namedDynamicNames, a.Wrapper.Name)
		}
		return
	}
	if p.state == stateVarargPosition {
		p.completeVarargPositionArguments()
	}
	p.processNamedArgument(a, a.Wrapper.Name)
}

func (p *argumentsMapper) processPositionArgument(a *Atom, isLast bool) {
	if p.state == stateNamedOnlyArguments {
		p.add(&ResolutionDiagnostic{Kind: DMixingNamedAndPositionArguments, Argument: a})
		return
	}
	assigned := p.currentPositioned
	if p.isIndexedSetOperator {
		last := p.valueParameterCount() - 1
		switch {
		case isLast:
			assigned = last
		case p.currentPositioned >= last:
			assigned = -1
		}
	}
	if assigned < 0 || assigned >= p.valueParameterCount() {
		p.add(&ResolutionDiagnostic{Kind: DTooManyArguments, Argument: a, Function: p.function})
		return
	}
	if !p.isVararg(assigned) {
		p.currentPositioned++
		p.put(ParamRef{Index: uint32(assigned)}, ResolvedCallArgument{Kind: ResolvedArgSimple, Simple: a})
		p.state = statePositionArguments
	} else {
		p.varargArguments = append(p.varargArguments, a)
		p.state = stateVarargPosition
	}
}

func (p *argumentsMapper) processNamedArgument(a *Atom, name sema.Name) {
	if t, ok := p.forbiddenTarget(); ok {
		p.add(&ResolutionDiagnostic{Kind: DNamedArgumentNotAllowed, Argument: a, Function: p.function, ForbiddenTarget: t})
	}
	allowsMixed := p.state != stateNamedOnlyArguments
	p.state = stateNamedOnlyArguments
	parameter, ok := p.findParameterByName(a, name)
	if !ok {
		return
	}
	if p.get(parameter) != nil {
		p.add(&ResolutionDiagnostic{Kind: DArgumentPassedTwice, Argument: a})
		return
	}
	p.put(parameter, ResolvedCallArgument{Kind: ResolvedArgSimple, Simple: a})
	if allowsMixed && parameter == (ParamRef{Index: uint32(p.currentPositioned)}) && p.currentPositioned < p.valueParameterCount() {
		p.state = statePositionArguments
		p.currentPositioned++
	}
}

func (p *argumentsMapper) processExternalArgument(external *Atom) {
	n := p.valueParameterCount()
	if n == 0 {
		p.add(&ResolutionDiagnostic{Kind: DTooManyArguments, Argument: external, Function: p.function})
		return
	}
	last := ParamRef{Index: uint32(n - 1)}
	if p.isDynamic {
		if existing := p.get(last); existing != nil {
			arguments := existing.Varargs
			if existing.Kind == ResolvedArgSimple {
				arguments = []*Atom{existing.Simple}
			}
			*existing = ResolvedCallArgument{Kind: ResolvedArgVararg, Varargs: append(append([]*Atom(nil), arguments...), external)}
		} else {
			p.put(last, ResolvedCallArgument{Kind: ResolvedArgSimple, Simple: external})
		}
		return
	}
	if p.isVararg(n - 1) {
		p.add(&ResolutionDiagnostic{Kind: DVarargArgumentOutsideParentheses, Argument: external, Parameter: last})
		return
	}
	if p.get(last) != nil {
		p.add(&ResolutionDiagnostic{Kind: DTooManyArguments, Argument: external, Function: p.function})
		return
	}
	p.put(last, ResolvedCallArgument{Kind: ResolvedArgSimple, Simple: external})
}

func (p *argumentsMapper) processDefaultsAndRunChecks() {
	var spreadErrors []*Atom
	for _, e := range p.result {
		if !e.Param.IsContext && p.isVararg(int(e.Param.Index)) {
			continue
		}
		if e.Argument.Kind != ResolvedArgSimple {
			panic(fmt.Sprintf("calls: incorrect resolved argument for parameter %+v: %+v", e.Param, e.Argument))
		}
		if w := e.Argument.Simple.Wrapper; w != nil && w.IsSpread {
			spreadErrors = append(spreadErrors, e.Argument.Simple)
		}
	}
	for _, a := range spreadErrors {
		p.add(&ResolutionDiagnostic{Kind: DNonVarargSpread, Argument: a})
	}
	for i := range p.valueParameterCount() {
		r := ParamRef{Index: uint32(i)}
		if p.get(r) != nil {
			continue
		}
		switch {
		case declaresDefaultValue(p.function, p.defaultValueScope, i):
			p.put(r, ResolvedCallArgument{Kind: ResolvedArgDefault})
		case p.isVararg(i):
			p.put(r, ResolvedCallArgument{Kind: ResolvedArgVararg})
		default:
			p.add(&ResolutionDiagnostic{Kind: DNoValueForParameter, Parameter: r, Function: p.function})
		}
	}
}

func (p *argumentsMapper) completeVarargPositionArguments() {
	if p.state != stateVarargPosition {
		panic("calls: incorrect state")
	}
	if p.varargArguments == nil {
		panic("calls: no vararg arguments")
	}
	p.put(ParamRef{Index: uint32(p.currentPositioned)}, ResolvedCallArgument{Kind: ResolvedArgVararg, Varargs: append([]*Atom(nil), p.varargArguments...)})
}

// paramAt is the index-th of valueAndContextParameters.
func (p *argumentsMapper) paramAt(i int) (ParamRef, bool) { return p.shape().at(i) }

func (p *argumentsMapper) paramCount() int { return p.shape().count() }

// paramShape are the parameter counts the mapper indexes (a value: the overridden-member
// callbacks capture it instead of the mapper, which then stays on the stack).
type paramShape struct {
	values, contexts int
	look             bool
}

func (p *argumentsMapper) shape() paramShape {
	return paramShape{len(p.signature.ValueParameters), len(p.signature.ContextParameters), p.lookInContextParameters}
}

func (s paramShape) at(i int) (ParamRef, bool) {
	if i < s.values {
		return ParamRef{Index: uint32(i)}, true
	} else if s.look && i-s.values < s.contexts {
		return ParamRef{IsContext: true, Index: uint32(i - s.values)}, true
	}
	return ParamRef{}, false
}

func (s paramShape) count() int {
	if s.look {
		return s.values + s.contexts
	}
	return s.values
}

func (p *argumentsMapper) parameterByName(name sema.Name) (ParamRef, bool) {
	if !p.nameToParameterSet {
		p.nameToParameterSet = true
		_, forbidden := p.forbiddenTarget()
		if areNamedArgumentsForbiddenIgnoringOverridden(p.function) && !forbidden {
			if p.originScope.Kind == OriginTypeScope {
				shape := p.shape()
				var named []namedParam
				memberscope.ProcessAllOverridden(p.originScope.Type, memberscope.OverriddenFunction, p.function, func(o sema.CallableSymbol) memberscope.ProcessorAction {
					if areNamedArgumentsForbiddenIgnoringOverridden(o) {
						return memberscope.Next
					}
					for i := range shape.count() {
						if n, ok := parameterNameAt(o, i, shape.look); ok && !n.IsSpecial() {
							r, _ := shape.at(i)
							named = append(named, namedParam{n, r})
						}
					}
					return memberscope.Stop
				})
				p.nameToParameter = append(p.nameToParameter, named...)
			}
		} else {
			for i := range p.paramCount() {
				r, _ := p.paramAt(i)
				vp := r.Get(p.signature)
				n := vp.Type.Attrs().ParameterName
				if n == 0 {
					n = vp.Name
				}
				if !n.IsSpecial() {
					p.nameToParameter = append(p.nameToParameter, namedParam{n, r})
				}
			}
		}
	}
	for _, e := range p.nameToParameter {
		if e.name == name {
			return e.param, true
		}
	}
	return ParamRef{}, false
}

func (p *argumentsMapper) findParameterByName(a *Atom, name sema.Name) (ParamRef, bool) {
	parameter, found := p.parameterByName(name)
	f := p.function
	overrideOrJava := f.Kind() == sema.CallableFunction && (memberscope.IsFromSupertypes(f) || isJavaOrEnhancement(f))
	look := p.lookInContextParameters
	ambiguous := false
	if !found {
		if overrideOrJava && p.originScope.Kind == OriginTypeScope {
			shape := p.shape()
			matched := -1
			var allowed sema.CallableSymbol // the last overridden member without a match
			memberscope.ProcessAllOverridden(p.originScope.Type, memberscope.OverriddenFunction, f, func(o sema.CallableSymbol) memberscope.ProcessorAction {
				if areNamedArgumentsForbiddenIgnoringOverridden(o) {
					return memberscope.Next
				}
				if matched >= 0 {
					if n, ok := parameterNameAt(o, matched, look); ok && !n.IsSpecial() && n != name {
						ambiguous = true
						return memberscope.Stop
					}
					return memberscope.Next
				}
				for i := range parameterCount(o, look) {
					n, _ := parameterNameAt(o, i, look)
					if n.IsSpecial() || n != name {
						continue
					}
					matched = i
					parameter, found = shape.at(i)
					if allowed != 0 {
						if _, ok := parameterNameAt(allowed, i, look); ok {
							ambiguous = true
							return memberscope.Stop
						}
					}
					return memberscope.Next
				}
				allowed = o
				return memberscope.Next
			})
		}
		if !found {
			p.add(&ResolutionDiagnostic{Kind: DNameNotFound, Argument: a, Function: f})
		}
	} else if overrideOrJava && p.originScope.Kind == OriginTypeScope {
		matched := -1
		for i, e := range p.nameToParameter {
			if e.name == name {
				matched = i
				break
			}
		}
		if matched >= 0 {
			memberscope.ProcessAllOverridden(p.originScope.Type, memberscope.OverriddenFunction, f, func(o sema.CallableSymbol) memberscope.ProcessorAction {
				if areNamedArgumentsForbiddenIgnoringOverridden(o) {
					return memberscope.Next
				}
				if n, ok := parameterNameAt(o, matched, look); ok && !n.IsSpecial() && n != name {
					ambiguous = true
					return memberscope.Stop
				}
				return memberscope.Next
			})
		}
	}
	if ambiguous {
		p.add(&ResolutionDiagnostic{Kind: DNameForAmbiguousParameter, Argument: a})
	}
	return parameter, found
}

func parameterCount(f sema.CallableSymbol, look bool) int {
	s := signatureOf(f)
	n := len(s.ValueParameters)
	if look {
		n += len(s.ContextParameters)
	}
	return n
}

// parameterNameAt is parameter_names(f, look)[i].
func parameterNameAt(f sema.CallableSymbol, i int, look bool) (sema.Name, bool) {
	s := signatureOf(f)
	if i < len(s.ValueParameters) {
		return s.ValueParameters[i].Name, true
	}
	if look && i-len(s.ValueParameters) < len(s.ContextParameters) {
		return s.ContextParameters[i-len(s.ValueParameters)].Name, true
	}
	return 0, false
}

// areNamedArgumentsForbiddenIgnoringOverridden: functions without stable parameter names (Java,
// hasStableParameterNames == false).
func areNamedArgumentsForbiddenIgnoringOverridden(f sema.CallableSymbol) bool {
	_, ok := forbiddenNamedArgumentsTargetIgnoringOverridden(f)
	return ok
}

func forbiddenNamedArgumentsTargetIgnoringOverridden(f sema.CallableSymbol) (ForbiddenNamedArgumentsTarget, bool) {
	// A substitution override has the parameter names of its original.
	f = memberscope.UnwrapSubstitutionOverrides(f)
	// unwrapFakeOverridesOrDelegated(): a member implemented by delegation has the parameter
	// names of the member it delegates to.
	for memberscope.IsDelegated(f) {
		original := f.Data().Original
		if original == 0 {
			break
		}
		f = memberscope.UnwrapSubstitutionOverrides(original)
	}
	d := f.Data()
	// `if (hasStableParameterNames) return null`: the constructor of a Java annotation class has
	// stable names, other Java members do not.
	if d.Origin.IsJava() {
		if st, ok := d.Status.Get(); ok && st.Has(sema.StatusHasStableParameterNames) {
			return 0, false
		}
		return NonKotlinFunction, true
	}
	// Synthetic invoke of function types.
	if d.Origin.Kind == sema.OriginBuiltIns && f.Name() == sema.KnownInvoke && d.DispatchClass != 0 {
		if _, ok := sema.FunctionTypeKindOf(d.DispatchClass); ok {
			return InvokeOnFunctionType, true
		}
	}
	return 0, false
}

// forbiddenNamedArgumentsTarget is forbiddenNamedArgumentsTargetOrNull(originScope): forbidden
// unless some overridden member allows named arguments.
func forbiddenNamedArgumentsTarget(f sema.CallableSymbol, origin OriginScope) (ForbiddenNamedArgumentsTarget, bool) {
	target, ok := forbiddenNamedArgumentsTargetIgnoringOverridden(f)
	if !ok || target != NonKotlinFunction || origin.Kind != OriginTypeScope || f.Kind() != sema.CallableFunction {
		return target, ok
	}
	allowed := false
	memberscope.ProcessAllOverridden(origin.Type, memberscope.OverriddenFunction, f, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		if _, forbidden := forbiddenNamedArgumentsTargetIgnoringOverridden(o); !forbidden {
			allowed = true
			return memberscope.Stop
		}
		return memberscope.Next
	})
	if allowed {
		return 0, false
	}
	return target, true
}

// defaultValueScope is the type scope of FirDefaultParametersResolver.declaresDefaultValue: the
// origin scope when it is a type scope; for importing scopes (a member imported from an object)
// the scope of the containing class.
func defaultValueScope(h Host, f sema.CallableSymbol, origin OriginScope) memberscope.TypeScope {
	switch origin.Kind {
	case OriginTypeScope:
		return origin.Type
	case OriginImporting:
		if f.Kind() != sema.CallableFunction {
			return nil
		}
		id := memberscope.ContainingClassLookupTag(f)
		if id == 0 {
			return nil
		}
		ss := h.Session()
		class, ok := ss.Resolver.ClassLike(ss.SessionId, id)
		if !ok {
			return nil
		}
		return ss.Scopes.ScopeForClass(class, memberscope.EmptySubstitutor, id)
	}
	return nil
}

// declaresDefaultValue is FirDefaultParametersResolver.declaresDefaultValue(function,
// originScope, index).
func declaresDefaultValue(f sema.CallableSymbol, scope memberscope.TypeScope, index int) bool {
	if signatureOf(f).ValueParameters[index].HasDefault {
		return true
	}
	if scope == nil || f.Kind() != sema.CallableFunction {
		return false
	}
	found := false
	memberscope.ProcessAllOverridden(scope, memberscope.OverriddenFunction, f, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		if vs := signatureOf(o).ValueParameters; index < len(vs) && vs[index].HasDefault {
			found = true
			return memberscope.Stop
		}
		return memberscope.Next
	})
	return found
}
