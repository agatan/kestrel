package checkers

// Port of crates/ktrs_resolve/src/checkers/declaration/multiple_defaults (kotlinc 2.4.21
// FirMultipleDefaultsInheritedFromSupertypesChecker).

import (
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

// multipleDefaultsInheritedFromSupertypesChecker is FirMultipleDefaultsInheritedFromSupertypesChecker.
func multipleDefaultsInheritedFromSupertypesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.ClassDecl); !ok {
		return
	}
	class, ok := d.Class()
	if !ok || ctx.R.ClassStatus(class).Has(sema.StatusExternal) {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil || classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	for _, name := range ctx.sortedCallableNames(scope) {
		memberscope.Prewarm(scope, memberscope.OverriddenFunction, name)
		var functions []sema.CallableSymbol
		scope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) { functions = append(functions, f) })
		for _, f := range functions {
			original := memberscope.UnwrapSubstitutionOverrides(f)
			if original.Kind() != sema.CallableFunction || memberscope.ContainingClassLookupTag(original) != class.ClassId() {
				continue
			}
			checkMultipleDefaults(ctx, d, class, original, scope, r)
		}
	}
}

func hasDefaultAt(f sema.CallableSymbol, i int) bool {
	s, ok := f.Data().Signature.Get()
	return ok && s != nil && i < len(s.ValueParameters) && s.ValueParameters[i].HasDefault
}

func checkMultipleDefaults(ctx *Context, d *DeclNode, class sema.ClassSymbol, function sema.CallableSymbol, scope memberscope.TypeScope, r *Reporter) {
	var overridden []sema.CallableSymbol
	memberscope.ProcessAllOverridden(scope, memberscope.OverriddenFunction, function, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		if s, ok := o.Data().Signature.Get(); ok && s != nil && slices.ContainsFunc(s.ValueParameters, func(p sema.ValueParam) bool { return p.HasDefault }) && !slices.Contains(overridden, o) {
			overridden = append(overridden, o)
		}
		return memberscope.Next
	})
	if len(overridden) <= 1 {
		return
	}
	isExplicitOverride := function.Data().Origin.IsSource() && !memberscope.IsIntersectionOverride(function) &&
		!memberscope.IsSubstitutionOverride(function) && !memberscope.IsDelegated(function)
	var immediate []sema.ClassId
	if supers, ok := class.Data().Supertypes.Get(); ok {
		for _, t := range supers {
			if id := t.ClassId(); id != 0 {
				immediate = append(immediate, id)
			}
		}
	}
	var k1WouldConsider []sema.CallableSymbol
	for _, o := range overridden {
		if c := memberscope.ContainingClassLookupTag(o); c != 0 && slices.Contains(immediate, c) {
			k1WouldConsider = append(k1WouldConsider, o)
		}
	}
	sig, ok := function.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	for index := range sig.ValueParameters {
		parameter := &sig.ValueParameters[index]
		var bases []sema.CallableSymbol
		for _, o := range overridden {
			if hasDefaultAt(o, index) {
				bases = append(bases, o)
			}
		}
		if len(bases) <= 1 {
			continue
		}
		count := 0
		for _, o := range k1WouldConsider {
			if hasDefaultAt(o, index) {
				count++
			}
		}
		k1WouldMiss := count <= 1
		rendered := make([]string, len(bases))
		for i, b := range bases {
			origin := ""
			if c := memberscope.ContainingClassLookupTag(b); c != 0 {
				origin = ", defined in " + c.FqName().String()
			}
			rendered[i] = "    " + resolver.RenderCallableSymbol(ctx.R, ctx.Session, b) + origin
		}
		args := []string{function.Data().Id.Name.String(), resolver.RenderValueParameter(ctx.R, ctx.Session, parameter), "\n" + strings.Join(rendered, "\n") + "\n"}
		report := func(source hir.Source, base string) {
			if k1WouldMiss {
				deprecation := "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE_DEPRECATION"
				if base == "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES" {
					deprecation = "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_DEPRECATION"
				}
				r.ReportDeprecation(source, deprecation, ctx.Language(), args...)
			} else {
				r.Report(source, base, args...)
			}
		}
		if !isExplicitOverride {
			report(d.Decl.Source, "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE")
			break
		}
		if parameter.Symbol == 0 {
			continue
		}
		if source, ok := sourceInArena(ctx, d.Arena, parameter.Symbol.Data().Origin); ok {
			report(source, "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES")
		}
	}
}

// ---- crates/ktrs_resolve/src/checkers/declaration/extension_shadowed (kotlinc 2.4.21
// FirExtensionShadowedByMemberChecker).

// extensionShadowedByMemberChecker is FirExtensionShadowedByMemberChecker.
func extensionShadowedByMemberChecker(ctx *Context, d *DeclNode, r *Reporter) {
	var isFunction bool
	switch d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		isFunction = true
	case *hir.PropertyDecl:
	default:
		return
	}
	declaration, ok := d.Callable()
	if !ok {
		return
	}
	status := resolver.CallableStatus(ctx.R, declaration)
	sig, ok := declaration.Data().Signature.Get()
	if !ok || sig == nil || sig.Receiver == 0 {
		return
	}
	receiver := sig.Receiver
	if hasHidesMembers(ctx, d, declaration) || ctx.Types().IsNullableType(receiver) || declaration.Name().IsSpecial() ||
		status.Has(sema.StatusActual) || status.Has(sema.StatusOverride) {
		return
	}
	receiverClass, ok := classSymbol(ctx, receiver)
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	ss := phase.ScopeSession(ctx.Session)
	scope := ss.UnsubstitutedScope(receiverClass)
	name := declaration.Name()
	first := func(process func(func(sema.CallableSymbol)), cond func(sema.CallableSymbol) bool) sema.CallableSymbol {
		var found sema.CallableSymbol
		process(func(m sema.CallableSymbol) {
			if found == 0 && cond(m) {
				found = m
			}
		})
		return found
	}
	var member sema.CallableSymbol
	if isFunction {
		member = first(func(f func(sema.CallableSymbol)) { scope.ProcessFunctionsByName(name, f) }, func(m sema.CallableSymbol) bool {
			return isVisibleForShadowing(ctx, m) && shadowsExtension(ctx, m, declaration)
		})
	} else {
		member = first(func(f func(sema.CallableSymbol)) { scope.ProcessPropertiesByName(name, f) }, func(m sema.CallableSymbol) bool {
			return isVisibleForShadowing(ctx, m) && !isExtensionCallable(m)
		})
	}
	if member != 0 {
		dep, hasDep := callableDeprecation(ctx, member)
		_, hiddenJdk := memberscope.HiddenEverywhereBesideSuperCallsStatus(memberscope.OriginalOrSelf(member))
		if !(hasDep && dep.Level == levelHidden) && !hiddenJdk {
			r.Report(d.Decl.Source, "EXTENSION_SHADOWED_BY_MEMBER", renderSymbolWithContainer(ctx, member))
			return
		}
	}
	if !isFunction {
		return
	}
	var properties []sema.CallableSymbol
	scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) { properties = append(properties, p) })
	invokeName := sema.NewName("invoke")
	for _, property := range properties {
		if !isVisibleForShadowing(ctx, property) || isExtensionCallable(property) || len(contextParameterTypes(property)) > 0 {
			continue
		}
		rt, ok := property.Data().ReturnType.Get()
		if !ok {
			continue
		}
		returnClass, ok := classSymbol(ctx, rt)
		if !ok {
			continue
		}
		returnScope := ss.UnsubstitutedScope(returnClass)
		invoke := first(func(f func(sema.CallableSymbol)) { returnScope.ProcessFunctionsByName(invokeName, f) }, func(m sema.CallableSymbol) bool {
			return isVisibleForShadowing(ctx, m) && resolver.CallableStatus(ctx.R, m).Has(sema.StatusOperator) && shadowsExtension(ctx, m, declaration)
		})
		if invoke != 0 {
			r.Report(d.Decl.Source, "EXTENSION_FUNCTION_SHADOWED_BY_MEMBER_PROPERTY_WITH_INVOKE", renderSymbolWithContainer(ctx, property), renderSymbolWithContainer(ctx, invoke))
			return
		}
	}
}

// hasHidesMembers: @HidesMembers on the symbol or, for local declarations, its annotation calls.
func hasHidesMembers(ctx *Context, d *DeclNode, c sema.CallableSymbol) bool {
	id := sema.StandardClassIDs().Annotations.HidesMembers
	if callableHasAnnotation(c, id) {
		return true
	}
	for _, a := range d.Decl.Annotations {
		if t := AnnotationClass(ctx, d.Arena, a); t != 0 && t.ClassId() == id {
			return true
		}
	}
	return false
}

func isExtensionCallable(c sema.CallableSymbol) bool {
	s, ok := c.Data().Signature.Get()
	return ok && s != nil && s.Receiver != 0
}

// isVisibleForShadowing is isVisible with dispatchReceiver = null.
func isVisibleForShadowing(ctx *Context, c sema.CallableSymbol) bool {
	switch resolver.CallableStatus(ctx.R, c).Visibility {
	case sema.Public:
		return true
	case sema.Internal:
		s, ok := memberscope.UnwrapFakeOverrides(c).Data().Origin.HasSession()
		return ok && (s == ctx.Session || slices.Contains(ctx.R.Session(ctx.Session).Friends, s))
	}
	return false
}

// shadowsExtension is FirFunctionSymbol.shadows(extension).
func shadowsExtension(ctx *Context, member, extension sema.CallableSymbol) bool {
	if isExtensionCallable(member) {
		return false
	}
	m, ok1 := member.Data().Signature.Get()
	e, ok2 := extension.Data().Signature.Get()
	if !ok1 || !ok2 || m == nil || e == nil || len(e.ValueParameters) != len(m.ValueParameters) {
		return false
	}
	varargPosition := func(s *sema.Signature) int {
		return slices.IndexFunc(s.ValueParameters, func(p sema.ValueParam) bool { return p.VarargElement != 0 })
	}
	if varargPosition(e) != varargPosition(m) {
		return false
	}
	ms, es := resolver.CallableStatus(ctx.R, member), resolver.CallableStatus(ctx.R, extension)
	if (es.Has(sema.StatusOperator) && !ms.Has(sema.StatusOperator)) || (es.Has(sema.StatusInfix) && !ms.Has(sema.StatusInfix)) {
		return false
	}
	if len(extension.Data().TypeParameters) != len(member.Data().TypeParameters) {
		return false
	}
	eStable, mStable := es.Has(sema.StatusHasStableParameterNames), ms.Has(sema.StatusHasStableParameterNames)
	for i, ep := range e.ValueParameters {
		mp := m.ValueParameters[i]
		if ep.HasDefault && !mp.HasDefault {
			return false
		}
		if eStable && (!mStable || ep.Name != mp.Name) {
			return false
		}
	}
	return isExtensionShadowedByMemberSignature(ctx, extension, member)
}
