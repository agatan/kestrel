package checkers

// Port of crates/ktrs_resolve/src/checkers/declaration/implementation_mismatch (kotlinc 2.4.21
// FirImplementationMismatchChecker).

import (
	"slices"
	"strconv"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

type dedupDiagnostic struct {
	source  hir.Source
	factory string
	args    []string
}

// dedupDiagnostics is reporter.deduplicating(): one diagnostic per element and factory.
type dedupDiagnostics struct{ reported []dedupDiagnostic }

func (d *dedupDiagnostics) report(source hir.Source, factory string, args ...string) {
	for _, x := range d.reported {
		if x.source == source && x.factory == factory {
			return
		}
	}
	d.reported = append(d.reported, dedupDiagnostic{source, factory, args})
}

// implementationMismatchChecker is FirImplementationMismatchChecker.
func implementationMismatchChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	source := d.Decl.Source
	if source.Src.IsNone() || !(source.Kind == sema.SrcReal || source.IsDesugared(sema.DEnumInitializer)) {
		return
	}
	if k.ClassKind == sema.KindAnnotationClass || k.ClassKind == sema.KindEnumClass {
		return
	}
	class, ok := d.Class()
	if !ok || ctx.R.ClassStatus(class).Has(sema.StatusExpect) {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil || classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	out := &dedupDiagnostics{}
	for _, name := range ctx.sortedCallableNames(scope) {
		memberscope.Prewarm(scope, memberscope.OverriddenFunction, name)
		memberscope.Prewarm(scope, memberscope.OverriddenProperty, name)
		var functions, properties []sema.CallableSymbol
		scope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) { functions = append(functions, f) })
		for _, f := range functions {
			checkInheritanceClash(ctx, class, source, f, scope, out)
			checkDifferentNamesForTheSameParameter(ctx, source, f, scope, out)
		}
		scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) { properties = append(properties, p) })
		for _, p := range properties {
			checkInheritanceClash(ctx, class, source, p, scope, out)
			checkValOverridesVar(ctx, source, p, scope, out)
		}
		checkConflictingMembers(ctx, d, class, source, functions, properties, scope, out)
	}
	for _, x := range out.reported {
		r.Report(x.source, x.factory, x.args...)
	}
}

func isVarProperty(c sema.CallableSymbol) bool {
	return c.Kind() == sema.CallableProperty && ovStatus(c).Has(sema.StatusIsVar)
}

// substituteTypeParametersOf is substituteTypeParameters(from, to).
func substituteTypeParametersOf(ctx *Context, t sema.TypeId, from, to sema.CallableSymbol) sema.TypeId {
	fp := from.Data().TypeParameters
	if len(fp) == 0 {
		return t
	}
	tp := to.Data().TypeParameters
	var subst []ts.ParamSubstitution
	for i, f := range fp {
		if i >= len(tp) {
			break
		}
		subst = append(subst, ts.ParamSubstitution{Param: f, Type: sema.TypeParameterType(tp[i], false)})
	}
	return ts.CreateSubstitutorByMap(subst, false).SubstituteOrSelf(ctx.Types(), t)
}

// canOverrideType is canOverride.
func canOverrideType(ctx *Context, inherited sema.CallableSymbol, inheritedType sema.TypeId, base sema.CallableSymbol, baseType sema.TypeId) bool {
	substituted := substituteTypeParametersOf(ctx, inheritedType, inherited, base)
	state := ts.NewTypeCheckerState(ctx.Types(), false, false, dnnEqualToFlexible(ctx), ts.NoHooks{})
	if isVarProperty(base) {
		return ts.EqualTypes(state, substituted, baseType)
	}
	return ts.IsSubtypeOf(state, substituted, baseType)
}

func checkInheritanceClash(ctx *Context, class sema.ClassSymbol, source hir.Source, symbol sema.CallableSymbol, scope memberscope.TypeScope, out *dedupDiagnostics) {
	report := func(m1, m2 sema.CallableSymbol, delegation bool) {
		var factory string
		switch {
		case m1.Kind() == sema.CallableProperty && m2.Kind() == sema.CallableProperty:
			switch {
			case isVarProperty(m1) || isVarProperty(m2):
				factory = "VAR_TYPE_MISMATCH_ON_INHERITANCE"
			case delegation:
				factory = "PROPERTY_TYPE_MISMATCH_BY_DELEGATION"
			default:
				factory = "PROPERTY_TYPE_MISMATCH_ON_INHERITANCE"
			}
		case delegation:
			factory = "RETURN_TYPE_MISMATCH_BY_DELEGATION"
		default:
			factory = "RETURN_TYPE_MISMATCH_ON_INHERITANCE"
		}
		out.report(source, factory, renderSymbolWithContainer(ctx, m1), renderSymbolWithContainer(ctx, m2))
	}
	if memberscope.IsSubstitutionOverride(symbol) {
		return
	}
	var intersection []sema.CallableSymbol
	switch {
	case memberscope.IsDelegated(symbol):
		all := memberscope.GetDirectOverridden(scope, symbol, false)
		cleared := all
		for _, s := range all {
			if memberscope.IsIntersectionOverride(s) {
				cleared = slices.Clone(s.Data().Intersections)
				break
			}
		}
		intersection = append(slices.Clone(cleared), symbol)
	case memberscope.IsIntersectionOverride(symbol):
		if memberscope.ContainingClassLookupTag(symbol) != class.ClassId() || memberscope.IsTrivialIntersection(memberscope.MemberWithBaseScope{Member: symbol, BaseScope: scope}) {
			return
		}
		intersection = symbol.Data().Intersections
	default:
		return
	}
	types := make([]sema.TypeId, len(intersection))
	for i, s := range intersection {
		t, ok := s.Data().ReturnType.Get()
		if !ok || t.IsError() {
			return
		}
		types[i] = t
	}
	var delegation sema.CallableSymbol
	var implementations []sema.CallableSymbol
	for _, s := range intersection {
		if memberscope.IsDelegated(s) && s.Data().DispatchClass == class.ClassId() {
			delegation = s
			break
		}
		if ovStatus(s).Modality != sema.Abstract {
			implementations = append(implementations, s)
		}
	}
	var clash [2]sema.CallableSymbol
	hasClash := false
	compatible := false
	for i := range intersection {
		all := true
		for j := range intersection {
			result := canOverrideType(ctx, intersection[i], types[i], intersection[j], types[j])
			if !result && !hasClash && !canOverrideType(ctx, intersection[j], types[j], intersection[i], types[i]) {
				clash, hasClash = [2]sema.CallableSymbol{intersection[i], intersection[j]}, true
			}
			if !result {
				all = false
				break
			}
		}
		if all {
			compatible = true
			break
		}
	}
	if hasClash && !compatible {
		report(clash[0], clash[1], false)
		return
	}
	if delegation == 0 && len(implementations) == 0 {
		return
	}
	implementation := delegation
	if implementation == 0 {
		if len(implementations) != 1 {
			return
		}
		implementation = implementations[0]
	}
	it, ok := implementation.Data().ReturnType.Get()
	if !ok {
		return
	}
	for i, b := range intersection {
		if !canOverrideType(ctx, implementation, it, b, types[i]) {
			report(implementation, b, delegation != 0)
			return
		}
	}
}

func checkValOverridesVar(ctx *Context, source hir.Source, symbol sema.CallableSymbol, scope memberscope.TypeScope, out *dedupDiagnostics) {
	if symbol.Kind() != sema.CallableProperty || isVarProperty(symbol) || !memberscope.IsDelegated(symbol) {
		return
	}
	for _, o := range memberscope.GetDirectOverridden(scope, symbol, true) {
		if isVarProperty(o) {
			out.report(source, "VAR_OVERRIDDEN_BY_VAL_BY_DELEGATION", renderSymbolWithContainer(ctx, symbol), renderSymbolWithContainer(ctx, o))
			return
		}
	}
}

func checkDifferentNamesForTheSameParameter(ctx *Context, source hir.Source, function sema.CallableSymbol, scope memberscope.TypeScope, out *dedupDiagnostics) {
	if function.Kind() != sema.CallableFunction || !memberscope.IsIntersectionOverride(function) {
		return
	}
	overridden := memberscope.GetDirectOverridden(scope, function, false)
	stable := func(s sema.CallableSymbol) bool { return ovStatus(s).Has(sema.StatusHasStableParameterNames) }
	for i, current := range overridden {
		if !stable(current) {
			continue
		}
		for _, other := range overridden[i+1:] {
			if !stable(other) {
				continue
			}
			a, ok1 := current.Data().Signature.Get()
			b, ok2 := other.Data().Signature.Get()
			if !ok1 || !ok2 || a == nil || b == nil {
				continue
			}
			for _, pair := range [2][2][]sema.ValueParam{{a.ValueParameters, b.ValueParameters}, {a.ContextParameters, b.ContextParameters}} {
				xs, ys := pair[0], pair[1]
				for index := 0; index < len(xs) && index < len(ys); index++ {
					if xs[index].Name != ys[index].Name {
						members := renderSymbolWithContainer(ctx, current) + ", " + renderSymbolWithContainer(ctx, other)
						out.report(source, "DIFFERENT_NAMES_FOR_THE_SAME_PARAMETER_IN_SUPERTYPES", xs[index].Name.String(), ys[index].Name.String(), strconv.Itoa(index), members)
					}
				}
			}
		}
	}
}

// isVisibleInClass is isVisibleInClass.
func isVisibleInClass(ctx *Context, class sema.ClassSymbol, c sema.CallableSymbol) bool {
	switch ovStatus(c).Visibility {
	case sema.Private, sema.PrivateToThis:
		return false
	case sema.PackagePrivate, sema.ProtectedAndPackage:
		o := memberscope.ContainingClassLookupTag(c)
		return o != 0 && o.Package() == class.ClassId().Package()
	case sema.Internal:
		member, ok1 := c.Data().Origin.HasSession()
		user, ok2 := class.Data().Origin.HasSession()
		return ok1 && ok2 && (member == user || slices.Contains(ctx.R.Session(user).Friends, member))
	}
	return true
}

type signatureKey struct {
	contexts   []sema.TypeId
	receiver   sema.TypeId
	values     []sema.TypeId
	isFunction bool
}

func (a *signatureKey) equal(b *signatureKey) bool {
	return slices.Equal(a.contexts, b.contexts) && a.receiver == b.receiver && a.isFunction == b.isFunction && slices.Equal(a.values, b.values)
}

func checkConflictingMembers(ctx *Context, d *DeclNode, class sema.ClassSymbol, source hir.Source, functions, properties []sema.CallableSymbol, scope memberscope.TypeScope, out *dedupDiagnostics) {
	var all []sema.CallableSymbol
	for _, f := range functions {
		if memberscope.IsIntersectionOverride(f) {
			for _, s := range memberscope.GetNonSubsumedOverriddenSymbols(memberscope.MemberWithBaseScope{Member: f, BaseScope: scope}) {
				if s.Kind() == sema.CallableFunction {
					all = append(all, s)
				}
			}
		} else {
			all = append(all, f)
		}
	}
	for _, p := range properties {
		if !memberscope.IsIntersectionOverride(p) {
			all = append(all, p)
		}
	}
	type group struct {
		key     signatureKey
		members []sema.CallableSymbol
	}
	var groups []group
	for _, c := range all {
		if !isVisibleInClass(ctx, class, c) {
			continue
		}
		sig, ok := c.Data().Signature.Get()
		if !ok || sig == nil {
			continue
		}
		key := signatureKey{receiver: sig.Receiver, isFunction: c.Kind() == sema.CallableFunction}
		for _, p := range sig.ContextParameters {
			key.contexts = append(key.contexts, p.Type)
		}
		if key.isFunction {
			key.values = []sema.TypeId{}
			for _, p := range sig.ValueParameters {
				key.values = append(key.values, p.Type)
			}
		}
		found := false
		for i := range groups {
			if groups[i].key.equal(&key) {
				groups[i].members = append(groups[i].members, c)
				found = true
				break
			}
		}
		if !found {
			groups = append(groups, group{key, []sema.CallableSymbol{c}})
		}
	}
	for _, g := range groups {
		var clash [2]sema.CallableSymbol
		found := false
		for i := 0; i+1 < len(g.members); i++ {
			if len(g.members[i].Data().TypeParameters) != len(g.members[i+1].Data().TypeParameters) {
				clash, found = [2]sema.CallableSymbol{g.members[i], g.members[i+1]}, true
				break
			}
		}
		if !found {
			continue
		}
		first := memberscope.UnwrapSubstitutionOverrides(clash[0])
		second := memberscope.UnwrapSubstitutionOverrides(clash[1])
		firstClass := memberscope.ContainingClassLookupTag(first)
		secondClass := memberscope.ContainingClassLookupTag(second)
		if firstClass == secondClass {
			continue
		}
		this := class.ClassId()
		realSource := func(c sema.CallableSymbol) (hir.Source, bool) {
			if !c.Data().Origin.IsSource() {
				return hir.Source{}, false
			}
			s, ok := sourceInArena(ctx, d.Arena, c.Data().Origin)
			return s, ok && s.Kind == sema.SrcReal
		}
		rendered := "\n" + resolver.RenderCallableSymbol(ctx.R, ctx.Session, clash[0]) + "\n" + resolver.RenderCallableSymbol(ctx.R, ctx.Session, clash[1])
		if s, ok := realSource(first); firstClass == this && ok {
			out.report(s, "CONFLICTING_OVERLOADS", rendered)
		} else if s, ok := realSource(second); secondClass == this && ok {
			out.report(s, "CONFLICTING_OVERLOADS", rendered)
		} else {
			members := renderSymbolWithContainer(ctx, clash[0]) + ", " + renderSymbolWithContainer(ctx, clash[1])
			out.report(source, "CONFLICTING_INHERITED_MEMBERS", class.ClassId().ShortName().String(), members)
		}
	}
}
