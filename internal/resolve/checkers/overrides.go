package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/overrides (kotlinc 2.4.21 FirOverrideChecker,
// FirOverridesBackwardCompatibilityHelper and checkParameterNameChangedOnOverride of
// FirFunctionParameterChecker).

import (
	"fmt"
	"slices"
	"sort"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

var platformDependentClassId = sema.ParseClassId("kotlin/internal/PlatformDependent")

func ovStatus(c sema.CallableSymbol) sema.Status { return memberscope.Status(c) }

// compareVisibilityBoth is Visibilities.compare (false: incomparable).
func compareVisibilityBoth(a, b sema.Visibility) (int, bool) {
	if c, ok := compareVisibility(a, b); ok {
		return c, true
	}
	if c, ok := compareVisibility(b, a); ok {
		return -c, true
	}
	return 0, false
}

func renderSymbolWithContainer(ctx *Context, c sema.CallableSymbol) string {
	return resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.CallableSym(c))
}

// nothingToOverrideCandidates are the NOTHING_TO_OVERRIDE candidates.
func nothingToOverrideCandidates(ctx *Context, member sema.CallableSymbol, scope memberscope.TypeScope) string {
	own := memberscope.ContainingClassLookupTag(member)
	var candidates []sema.CallableSymbol
	collect := func(c sema.CallableSymbol) {
		m := ovStatus(c).Modality
		if (m == sema.Open || m == sema.Abstract) && memberscope.ContainingClassLookupTag(memberscope.UnwrapFakeOverrides(c)) != own {
			candidates = append(candidates, c)
		}
	}
	if member.Kind() == sema.CallableProperty {
		scope.ProcessPropertiesByName(member.Name(), collect)
	} else {
		scope.ProcessFunctionsByName(member.Name(), collect)
	}
	if len(candidates) == 0 {
		return ""
	}
	var b strings.Builder
	b.WriteString(" Potential signatures for overriding:")
	for _, c := range candidates {
		b.WriteString("\n")
		b.WriteString(resolver.RenderCallableSymbol(ctx.R, ctx.Session, c))
	}
	return b.String()
}

// overrideChecker is FirOverrideChecker.
func overrideChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	supers, _ := class.Data().Supertypes.Get()
	for _, t := range supers {
		if t.IsError() {
			return
		}
	}
	hasCallables := false
	for _, m := range k.Declarations {
		switch d.Arena.Decl(m).Kind.(type) {
		case *hir.FunctionDecl, *hir.PropertyDecl:
			hasCallables = true
		}
	}
	mayHaveIntersections := len(supers) > 1
	if !(hasCallables || mayHaveIntersections) || classReachesItself(ctx, class) {
		return
	}
	ss := phase.ScopeSession(ctx.Session)
	scope := ss.UnsubstitutedScope(class)
	if mayHaveIntersections {
		checkIntersectionOverrides(ctx, class, d.Decl.Source, scope, r)
	}
	for _, m := range k.Declarations {
		decl := d.Arena.Decl(m)
		s := ctx.SymbolOf(d.Arena, m)
		if s.Kind != resolver.DeclCallable {
			continue
		}
		member := s.Callable
		if member.Kind() != sema.CallableFunction && member.Kind() != sema.CallableProperty {
			continue
		}
		src := decl.Source
		checked := src.IsReal() || (src.Kind == sema.SrcDesugared && (src.D == sema.DPropertyFromParameter || src.D == sema.DDataClassComponentFunction || src.D == sema.DDataClassCopyFunction))
		if !checked {
			continue
		}
		checkOverrideMember(ctx, d.Arena, member, decl, d.Decl, class, scope, ss, r)
	}
}

// isVisibleFromSubclass is visibilityChecker.isVisible(overridden, ...) from a subclass member.
func isVisibleFromSubclass(ctx *Context, member, overridden sema.CallableSymbol) bool {
	switch ovStatus(overridden).Visibility {
	case sema.Private, sema.PrivateToThis:
		return false
	case sema.Internal:
		s, ok := overridden.Data().Origin.HasSession()
		return ok && (s == ctx.Session || slices.Contains(ctx.R.Session(ctx.Session).Friends, s))
	case sema.PackagePrivate:
		dc := member.Data().DispatchClass
		return dc != 0 && overridden.Data().Id.Package == dc.Package()
	}
	return true
}

func dnnEqualToFlexible(ctx *Context) bool { return ts.Kotlin22.AtMost(ctx.Language().LanguageVersion) }

// returnTypeCompatible is the return type check of OverrideCheckerUtils.checkReturnType.
func returnTypeCompatible(ctx *Context, member, o sema.CallableSymbol, own sema.TypeId) (bool, bool) {
	base, ok := tryCalculateReturnType(ctx, o)
	if !ok {
		return true, false
	}
	base = substituteAllTypeParameters(ctx, base, member, o)
	isVar := o.Kind() == sema.CallableProperty && ovStatus(o).Has(sema.StatusIsVar)
	state := ts.NewTypeCheckerState(ctx.Types(), false, false, dnnEqualToFlexible(ctx), ts.NoHooks{})
	if isVar {
		return ts.EqualTypes(state, own, base), true
	}
	return ts.IsSubtypeOf(state, own, base), true
}

// tryCalculateReturnType is returnTypeCalculator.tryCalculateReturnType: the return type, or
// the deferred one of a copy or an enhanced Java member computed now.
func tryCalculateReturnType(ctx *Context, s sema.CallableSymbol) (sema.TypeId, bool) {
	if t, ok := s.Data().ReturnType.Get(); ok {
		return t, true
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return 0, false
	}
	return memberscope.CalculateDeferredForceLazyResolution.ComputeReturnType(phase.ScopeSession(ctx.Session).Env, s)
}

// checkSuspendOverride is checkSuspend: a suspend mismatch with the overridden members.
func checkSuspendOverride(ctx *Context, member sema.CallableSymbol, overridden []sema.CallableSymbol, source hir.Source, r *Reporter) {
	isSuspend := func(c sema.CallableSymbol) bool { return ovStatus(c).Has(sema.StatusSuspend) }
	for _, mismatch := range overridden {
		if isSuspend(mismatch) == isSuspend(member) {
			continue
		}
		conflicting := false
		for _, o := range overridden {
			conflicting = conflicting || isSuspend(o) != isSuspend(mismatch)
		}
		if conflicting {
			class := ""
			if dc := member.Data().DispatchClass; dc != 0 {
				class = dc.ShortName().String()
			}
			members := make([]string, len(overridden))
			for i, o := range overridden {
				members[i] = renderSymbolWithContainer(ctx, o)
			}
			r.Report(source, "CONFLICTING_INHERITED_MEMBERS", class, strings.Join(members, ", "))
		} else {
			name := "SUSPEND_OVERRIDDEN_BY_NON_SUSPEND"
			if isSuspend(member) {
				name = "NON_SUSPEND_OVERRIDDEN_BY_SUSPEND"
			}
			r.Report(source, name, member.Name().String(), renderSymbolWithContainer(ctx, mismatch))
		}
		break
	}
}

func checkOverrideMember(ctx *Context, a Arena, member sema.CallableSymbol, decl, classDecl *hir.Decl, class sema.ClassSymbol, scope memberscope.TypeScope, ss *memberscope.ScopeSession, r *Reporter) {
	overridden := memberscope.GetDirectOverriddenSafe(scope, member)
	source, classSource := decl.Source, classDecl.Source
	st := ovStatus(member)
	checkSuspendOverride(ctx, member, overridden, source, r)
	if decl.Source.IsDesugared(sema.DDataClassComponentFunction) || decl.Source.IsDesugared(sema.DDataClassCopyFunction) {
		var conflicting sema.CallableSymbol
		for _, o := range overridden {
			if ovStatus(o).Modality == sema.Final {
				conflicting = o
				break
			}
		}
		if conflicting == 0 {
			if own, ok := member.Data().ReturnType.Get(); ok && !own.IsError() {
				for _, o := range overridden {
					if ok, known := returnTypeCompatible(ctx, member, o, own); known && !ok {
						conflicting = o
						break
					}
				}
			}
		}
		if conflicting != 0 {
			r.Report(classSource, "DATA_CLASS_OVERRIDE_CONFLICT", resolver.RenderCallableSymbol(ctx.R, ctx.Session, member), renderSymbolWithContainer(ctx, conflicting))
		}
		if member.Name().String() == "copy" && len(overridden) > 0 {
			if owner := memberscope.ContainingClassLookupTag(overridden[0]); owner != 0 {
				r.Report(classSource, "DATA_CLASS_OVERRIDE_DEFAULT_VALUES", member.Name().String(), owner.ShortName().String())
			}
		}
		return
	}
	if !st.Has(sema.StatusOverride) {
		if len(overridden) == 0 || overrideCanBeOmitted(ctx, overridden, ss) {
			return
		}
		for _, o := range overridden {
			o = memberscope.OriginalOrSelf(o)
			if !isVisibleFromSubclass(ctx, member, o) {
				continue
			}
			if owner := memberscope.ContainingClassLookupTag(o); owner != 0 {
				r.Report(source, "VIRTUAL_MEMBER_HIDDEN", member.Name().String(), owner.ShortName().String())
			}
			return
		}
		return
	}
	if len(overridden) == 0 {
		r.Report(source, "NOTHING_TO_OVERRIDE", member.Name().String(), nothingToOverrideCandidates(ctx, member, scope))
		return
	}
	checkOverriddenExperimentalities(ctx, a, member, decl, classDecl, class, overridden, r)
	for _, f := range overridden {
		if ovStatus(f).Modality == sema.Final {
			if owner := memberscope.ContainingClassLookupTag(f); owner != 0 {
				r.Report(source, "OVERRIDING_FINAL_MEMBER", f.Name().String(), owner.ShortName().String())
			}
			break
		}
	}
	if member.Kind() == sema.CallableProperty {
		isVar := func(c sema.CallableSymbol) bool { return ovStatus(c).Has(sema.StatusIsVar) }
		if !isVar(member) {
			for _, v := range overridden {
				if v.Kind() == sema.CallableProperty && isVar(v) {
					r.Report(source, "VAR_OVERRIDDEN_BY_VAL", renderSymbolWithContainer(ctx, v), resolver.RenderCallableSymbol(ctx.R, ctx.Session, member))
					break
				}
			}
			if !st.Has(sema.StatusLateinit) {
				for _, v := range overridden {
					if v.Kind() == sema.CallableProperty && ovStatus(v).Has(sema.StatusLateinit) && !isVar(v) {
						r.Report(source, "LATEINIT_VAL_OVERRIDDEN_BY_VAL", v.Name().String(), member.Name().String())
						break
					}
				}
			}
		}
	}
	checkVisibilityOfMember(a, member, decl, st.Visibility, overridden, r)
	checkOverrideDeprecation(ctx, scope, member, overridden, source, r)
	if member.Kind() == sema.CallableFunction {
		if f, ok := decl.Kind.(*hir.FunctionDecl); ok {
			for _, p := range f.ValueParameters {
				if vp, ok := a.Decl(p).Kind.(*hir.ValueParameterDecl); ok && vp.DefaultValue != nil {
					if root, ok := codeRoot(ctx, a, *vp.DefaultValue); ok {
						r.Report(root.Expr.Source, "DEFAULT_VALUE_NOT_ALLOWED_IN_OVERRIDE")
					}
				}
			}
		}
	}
	own, ok := member.Data().ReturnType.Get()
	if !ok || own.IsError() {
		return
	}
	for _, o := range overridden {
		if ok, known := returnTypeCompatible(ctx, member, o, own); known && !ok {
			name := "PROPERTY_TYPE_MISMATCH_ON_OVERRIDE"
			switch {
			case member.Kind() == sema.CallableFunction:
				name = "RETURN_TYPE_MISMATCH_ON_OVERRIDE"
			case ovStatus(member).Has(sema.StatusIsVar):
				name = "VAR_TYPE_MISMATCH_ON_OVERRIDE"
			}
			r.Report(source, name, resolver.RenderCallableSymbol(ctx.R, ctx.Session, member), renderSymbolWithContainer(ctx, o))
			return
		}
	}
}

type overriddenPair struct {
	overridden, named sema.CallableSymbol
}

// checkIntersectionOverrides is checkMember of the intersection overrides the class's scope creates.
func checkIntersectionOverrides(ctx *Context, class sema.ClassSymbol, source hir.Source, scope memberscope.TypeScope, r *Reporter) {
	classId := class.ClassId()
	isOwn := func(c sema.CallableSymbol) bool {
		o := c.Data().Origin
		return o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynIntersectionOverride && memberscope.ContainingClassLookupTag(c) == classId
	}
	var members []sema.CallableSymbol
	for _, name := range ctx.sortedCallableNames(scope) {
		scope.ProcessPropertiesByName(name, func(c sema.CallableSymbol) {
			if isOwn(c) {
				members = append(members, c)
			}
		})
		scope.ProcessFunctionsByName(name, func(c sema.CallableSymbol) {
			if isOwn(c) {
				members = append(members, c)
			}
		})
	}
	for _, member := range members {
		if !ensureKnownVisibility(ovStatus(member).Visibility, member.Name().String(), source, false, r) {
			continue
		}
		overridden := memberscope.GetDirectOverriddenSafe(scope, member)
		if len(overridden) == 0 {
			continue
		}
		// checkMember of an intersection override of this class: checkSuspend, on the class.
		checkSuspendOverride(ctx, member, overridden, source, r)
		var acc sema.PropertyAccessors
		if member.Kind() == sema.CallableProperty {
			acc, _ = member.Data().Accessors.Get()
		}
		if acc.Getter == 0 && acc.Setter == 0 {
			pairs := make([]overriddenPair, len(overridden))
			for i, o := range overridden {
				pairs[i] = overriddenPair{o, o}
			}
			checkOverrideVisibility(ovStatus(member).Visibility, pairs, source, false, r)
			continue
		}
		overriddenAccessors := func(o sema.CallableSymbol) sema.PropertyAccessors {
			if o.Kind() == sema.CallableProperty {
				a, _ := o.Data().Accessors.Get()
				return a
			}
			return sema.PropertyAccessors{}
		}
		differs := func(a sema.CallableSymbol) bool { return ovStatus(a).Visibility != ovStatus(member).Visibility }
		if acc.Getter != 0 {
			var pairs []overriddenPair
			for _, o := range overridden {
				g := overriddenAccessors(o).Getter
				if g == 0 {
					g = o
				}
				pairs = append(pairs, overriddenPair{g, o})
			}
			if ensureKnownVisibility(ovStatus(acc.Getter).Visibility, "accessor", source, differs(acc.Getter), r) {
				checkOverrideVisibility(ovStatus(acc.Getter).Visibility, pairs, source, differs(acc.Getter), r)
			}
		}
		if acc.Setter != 0 {
			var pairs []overriddenPair
			for _, o := range overridden {
				if s := overriddenAccessors(o).Setter; s != 0 {
					pairs = append(pairs, overriddenPair{s, o})
				}
			}
			if ensureKnownVisibility(ovStatus(acc.Setter).Visibility, "accessor", source, differs(acc.Setter), r) {
				checkOverrideVisibility(ovStatus(acc.Setter).Visibility, pairs, source, differs(acc.Setter), r)
			}
		}
	}
}

// deprecationWithAccessors is getDeprecation(...) of a callable with its accessors' fallback.
func deprecationWithAccessors(ctx *Context, c sema.CallableSymbol) (deprecationInfo, bool) {
	if d, ok := callableDeprecation(ctx, c); ok {
		return d, true
	}
	if c.Kind() != sema.CallableProperty && c.Kind() != sema.CallableSyntheticProperty {
		return deprecationInfo{}, false
	}
	acc, ok := memberscope.UnwrapFakeOverrides(c).Data().Accessors.Get()
	if !ok {
		return deprecationInfo{}, false
	}
	if acc.Getter != 0 {
		if d, ok := callableDeprecation(ctx, acc.Getter); ok {
			return d, true
		}
	}
	if acc.Setter != 0 {
		return callableDeprecation(ctx, acc.Setter)
	}
	return deprecationInfo{}, false
}

// checkOverrideDeprecation is checkDeprecation.
func checkOverrideDeprecation(ctx *Context, scope memberscope.TypeScope, member sema.CallableSymbol, overridden []sema.CallableSymbol, source hir.Source, r *Reporter) {
	if _, ok := deprecationWithAccessors(ctx, member); ok {
		return
	}
	if len(overridden) > 0 {
		all := true
		for _, o := range overridden {
			if _, ok := deprecationWithAccessors(ctx, o); !ok {
				all = false
				break
			}
		}
		if all {
			o := overridden[0]
			d, _ := deprecationWithAccessors(ctx, o)
			r.Report(source, "OVERRIDE_DEPRECATION", o.Name().String(), d.Message)
			return
		}
	}
	var replacement string
	switch member.Name().String() {
	case "getFirst":
		replacement = "first()"
	case "getLast":
		replacement = "last()"
	case "toArray":
	default:
		return
	}
	if member.Kind() != sema.CallableFunction {
		return
	}
	var hidden sema.CallableSymbol
	memberscope.ProcessAllOverridden(scope, memberscope.OverriddenFunction, member, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		if memberscope.HiddenStatusOfCall(o, false, true) == memberscope.CallVisibleWithDeprecation {
			hidden = o
			return memberscope.Stop
		}
		return memberscope.Next
	})
	if hidden == 0 {
		return
	}
	message := "This declaration is redundant in Kotlin and might be removed soon."
	if replacement != "" {
		message = fmt.Sprintf("This declaration will be renamed in a future version of Kotlin. Please consider using the '%s' stdlib extension if the collection supports fast random access.", replacement)
	}
	r.Report(source, "OVERRIDE_DEPRECATION", hidden.Name().String(), message)
}

// checkVisibilityOfMember is checkVisibility of a declared member.
func checkVisibilityOfMember(a Arena, member sema.CallableSymbol, decl *hir.Decl, visibility sema.Visibility, overridden []sema.CallableSymbol, r *Reporter) {
	var acc sema.PropertyAccessors
	if member.Kind() == sema.CallableProperty {
		acc, _ = member.Data().Accessors.Get()
	}
	if acc.Getter == 0 && acc.Setter == 0 {
		pairs := make([]overriddenPair, len(overridden))
		for i, o := range overridden {
			pairs[i] = overriddenPair{o, o}
		}
		checkOverrideVisibility(visibility, pairs, decl.Source, false, r)
		return
	}
	if len(overridden) == 0 {
		return
	}
	p, ok := decl.Kind.(*hir.PropertyDecl)
	if !ok {
		panic("checkers: property symbol without a property declaration")
	}
	accessorSource := func(id sema.DeclId) hir.Source {
		if id != 0 {
			if s := a.Decl(id).Source; s.IsReal() {
				return s
			}
		}
		return decl.Source
	}
	overriddenAccessors := func(o sema.CallableSymbol) sema.PropertyAccessors {
		if o.Kind() == sema.CallableProperty || o.Kind() == sema.CallableSyntheticProperty {
			x, _ := o.Data().Accessors.Get()
			return x
		}
		return sema.PropertyAccessors{}
	}
	if acc.Getter != 0 {
		var pairs []overriddenPair
		for _, o := range overridden {
			g := overriddenAccessors(o).Getter
			if g == 0 {
				g = o
			}
			pairs = append(pairs, overriddenPair{g, o})
		}
		checkOverrideVisibility(ovStatus(acc.Getter).Visibility, pairs, accessorSource(p.Getter), false, r)
	}
	if acc.Setter != 0 {
		var pairs []overriddenPair
		for _, o := range overridden {
			if s := overriddenAccessors(o).Setter; s != 0 {
				pairs = append(pairs, overriddenPair{s, o})
			}
		}
		checkOverrideVisibility(ovStatus(acc.Setter).Visibility, pairs, accessorSource(p.Setter), false, r)
	}
}

// ensureKnownVisibility is ensureKnownVisibility.
func ensureKnownVisibility(v sema.Visibility, name string, source hir.Source, warning bool, r *Reporter) bool {
	if v != sema.UnknownVisibility {
		return true
	}
	factory := "CANNOT_INFER_VISIBILITY"
	if warning {
		factory = "CANNOT_INFER_VISIBILITY_WARNING"
	}
	r.Report(source, factory, name)
	return false
}

// checkOverrideVisibility is checkVisibility against the overridden callables.
func checkOverrideVisibility(visibility sema.Visibility, overridden []overriddenPair, source hir.Source, warning bool, r *Reporter) {
	change, weaken := "CANNOT_CHANGE_ACCESS_PRIVILEGE", "CANNOT_WEAKEN_ACCESS_PRIVILEGE"
	if warning {
		change, weaken = "CANNOT_CHANGE_ACCESS_PRIVILEGE_WARNING", "CANNOT_WEAKEN_ACCESS_PRIVILEGE_WARNING"
	}
	type entry struct {
		named    sema.CallableSymbol
		v        sema.Visibility
		accessor bool
		key      int
	}
	entries := make([]entry, len(overridden))
	for i, p := range overridden {
		v := ovStatus(p.overridden).Visibility
		key := -1 << 31
		if c, ok := compareVisibilityBoth(visibility, v); ok {
			key = c
		}
		entries[i] = entry{p.named, v, p.overridden.Kind() == sema.CallablePropertyAccessor, key}
	}
	sort.SliceStable(entries, func(i, j int) bool { return entries[i].key < entries[j].key })
	for _, e := range entries {
		owner := memberscope.ContainingClassLookupTag(e.named)
		if owner == 0 {
			continue
		}
		name := e.named.Name().String()
		if e.accessor {
			name = "accessor"
		}
		c, ok := compareVisibilityBoth(visibility, e.v)
		switch {
		case !ok:
			r.Report(source, change, resolver.RenderVisibility(visibility), name, owner.ShortName().String())
			return
		case c < 0:
			r.Report(source, weaken, resolver.RenderVisibility(visibility), name, owner.ShortName().String())
			return
		}
	}
}

// substituteAllTypeParameters is substituteAllTypeParameters.
func substituteAllTypeParameters(ctx *Context, t sema.TypeId, member, base sema.CallableSymbol) sema.TypeId {
	own := member.Data().TypeParameters
	if len(own) == 0 {
		return t
	}
	var subst []ts.ParamSubstitution
	for i, from := range base.Data().TypeParameters {
		if i >= len(own) {
			break
		}
		subst = append(subst, ts.ParamSubstitution{Param: from, Type: sema.TypeParameterType(own[i], false)})
	}
	return ts.CreateSubstitutorByMap(subst, false).SubstituteOrSelf(ctx.Types(), t)
}

// overrideCanBeOmitted is FirOverridesBackwardCompatibilityHelper.overrideCanBeOmitted.
func overrideCanBeOmitted(ctx *Context, overridden []sema.CallableSymbol, ss *memberscope.ScopeSession) bool {
	var visited []sema.CallableSymbol
	for _, o := range overridden {
		if !canBeImplicitlyOverridden(ctx, o, ss, &visited) {
			return false
		}
	}
	return true
}

func canBeImplicitlyOverridden(ctx *Context, symbol sema.CallableSymbol, ss *memberscope.ScopeSession, visited *[]sema.CallableSymbol) bool {
	if ovStatus(symbol).Modality == sema.Final {
		return false
	}
	if slices.Contains(*visited, symbol) {
		return true
	}
	*visited = append(*visited, symbol)
	original := memberscope.OriginalOrSelf(symbol)
	// The HIDDEN_FAKE List.getFirst/getLast of a JDK before 21 (KT-65440) is no member of the
	// JDK in use: a function of the same name overrides it implicitly (calls of it are deprecated,
	// testsWithJava17/newListMethods.kt), it hides nothing.
	if st, ok := memberscope.HiddenEverywhereBesideSuperCallsStatus(original); ok && st == memberscope.JdkHiddenFake {
		return true
	}
	if callableHasAnnotation(original, platformDependentClassId) {
		return true
	}
	if !original.Data().Origin.IsJava() {
		return false
	}
	ownerId := memberscope.ContainingClassLookupTag(original)
	if ownerId != 0 {
		if _, ok := firjava.JavaToKotlin().MapKotlinToJava(ownerId.FqName()); ok {
			return true
		}
	}
	var owner sema.ClassSymbol
	if ownerId != 0 {
		owner, _ = ctx.classLike(ownerId)
	}
	if ovStatus(original).Modality != sema.Abstract && owner != 0 {
		if k, ok := ctx.R.ClassKind(owner); !ok || k != sema.KindInterface {
			return false
		}
	}
	if owner == 0 {
		return false
	}
	base := memberscope.GetDirectOverriddenSafe(ss.UnsubstitutedScope(owner), original)
	if len(base) == 0 {
		return false
	}
	for _, b := range base {
		if !canBeImplicitlyOverridden(ctx, b, ss, visited) {
			return false
		}
	}
	return true
}

// parameterNameChangedOnOverrideChecker is checkParameterNameChangedOnOverride.
func parameterNameChangedOnOverrideChecker(ctx *Context, d *DeclNode, r *Reporter) {
	f, ok := d.Decl.Kind.(*hir.FunctionDecl)
	if !ok {
		return
	}
	member, ok := d.Callable()
	if !ok {
		return
	}
	st, ok := member.Data().Status.Get()
	if !ok || !st.Has(sema.StatusOverride) || !st.Has(sema.StatusHasStableParameterNames) {
		return
	}
	phase := ctx.Bodies.Phase()
	n := len(ctx.ContainingDeclarations)
	if phase == nil || n == 0 || ctx.ContainingDeclarations[n-1].Symbol.Kind != resolver.DeclClass {
		return
	}
	class := ctx.ContainingDeclarations[n-1].Symbol.Class
	if classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	memberscope.Prewarm(scope, memberscope.OverriddenFunction, member.Name())
	for _, o := range memberscope.GetDirectOverridden(scope, member, true) {
		if !ovStatus(o).Has(sema.StatusHasStableParameterNames) {
			continue
		}
		sig, ok := o.Data().Signature.Get()
		if !ok || sig == nil {
			continue
		}
		owner := ""
		if id := memberscope.ContainingClassLookupTag(o); id != 0 {
			owner = id.ShortName().String()
		}
		check := func(ps []sema.DeclId, ops []sema.ValueParam) {
			for i, p := range ps {
				if i >= len(ops) {
					break
				}
				pd := d.Arena.Decl(p)
				if pd.Name != ops[i].Name {
					r.Report(pd.Source, "PARAMETER_NAME_CHANGED_ON_OVERRIDE", owner, ops[i].Name.String())
				}
			}
		}
		check(f.ValueParameters, sig.ValueParameters)
		check(f.ContextParameters, sig.ContextParameters)
	}
}
