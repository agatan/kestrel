package memberscope

// Port of the function part of JavaClassUseSiteMemberScope (collectFunctions,
// processSpecialFunctions, isVisibleInCurrentClass, isOverriddenFunction, the renamed and
// hidden copies of FirRenamedForOverrideSymbolsStorage) and of JavaScopeUtils.kt
// (BuiltinMethodsWithSpecialGenericSignature, BuiltinMethodsWithDifferentJvmName,
// ClassicBuiltinSpecialProperties) via crates/kestrel_resolve/src/java/special.rs.
//
// Java methods may implement built-in members under a different signature: with erased value
// parameters (contains(Object) for Collection.contains(E)) or under a different name (charAt
// for CharSequence.get, remove(int) for MutableList.removeAt, intValue for Number.toInt). The
// scope shows such members under their Kotlin signature, with copies of the Java methods;
// copies that would clash are hidden (IsHiddenToOvercomeSignatureClash).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ----------------------------------------------------------------------------- side tables

var (
	hiddenCopies     shardedMap[sema.CallableSymbol, struct{}]
	initialSignature shardedMap[sema.CallableSymbol, sema.CallableSymbol]
	copies           shardedMap[copyKey, sema.CallableSymbol]
	suspendViews     shardedMap[sema.CallableSymbol, sema.CallableSymbol]
)

// copyKey is FirRenamedForOverrideSymbolsStorage's key: (class, original, name, hidden,
// parameter source).
type copyKey struct {
	class          sema.ClassSymbol
	original       sema.CallableSymbol
	name           sema.Name
	hidden         bool
	parametersFrom sema.CallableSymbol
}

func unenhanced(s sema.CallableSymbol) (sema.CallableSymbol, bool) {
	if i := firjava.EnhancedMemberInfoOf(s); i != nil {
		return i.Unenhanced, true
	}
	return 0, false
}

// IsHiddenToOvercomeSignatureClash is isHiddenToOvercomeSignatureClash: the copy is invisible to
// calls (but still overrides). The enhanced version of a copy keeps it (attributes.copy() of
// the enhancement).
func IsHiddenToOvercomeSignatureClash(s sema.CallableSymbol) bool {
	if _, ok := hiddenCopies.get(s); ok {
		return true
	}
	if u, ok := unenhanced(s); ok {
		_, ok := hiddenCopies.get(u)
		return ok
	}
	return false
}

// InitialSignature is initialSignatureAttr: the Java method a renamed or re-typed copy was made
// from (kept by the enhanced version of a copy).
func InitialSignature(s sema.CallableSymbol) (sema.CallableSymbol, bool) {
	if i, ok := initialSignature.get(s); ok {
		return i, true
	}
	if u, ok := unenhanced(s); ok {
		return initialSignature.get(u)
	}
	return 0, false
}

// isConventionName is OperatorConventions.isConventionName.
func isConventionName(name sema.Name) bool {
	n := name.String()
	switch n {
	case "get", "set", "getValue", "setValue", "provideDelegate", "invoke", "contains", "iterator", "next", "hasNext", "equals", "compareTo",
		"times", "plus", "minus", "div", "rem", "rangeTo", "rangeUntil", "unaryPlus", "unaryMinus", "not", "inv", "inc", "dec",
		"timesAssign", "divAssign", "remAssign", "plusAssign", "minusAssign":
		return true
	}
	d, ok := strings.CutPrefix(n, "component")
	if !ok || d == "" {
		return false
	}
	for i := 0; i < len(d); i++ {
		if d[i] < '0' || d[i] > '9' {
			return false
		}
	}
	return true
}

func mustStatus(s sema.CallableSymbol) sema.Status {
	st, ok := s.Data().Status.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: %v has no status", s.Data().Id))
	}
	return st
}

func mustSignature(s sema.CallableSymbol) *sema.Signature {
	sig, ok := s.Data().Signature.Get()
	if !ok || sig == nil {
		panic(fmt.Sprintf("memberscope: %v has no signature", s.Data().Id))
	}
	return sig
}

func mustReturnType(s sema.CallableSymbol) sema.TypeId {
	t, ok := s.Data().ReturnType.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: %v has no return type", s.Data().Id))
	}
	return t
}

// copyFunction is a copy of original in class (buildJavaMethodCopy / buildNamedFunctionCopy):
// renamed to name, with the parameter types of parametersFrom when given, possibly hidden.
func copyFunction(class sema.ClassSymbol, original sema.CallableSymbol, name sema.Name, hidden bool, parametersFrom, initial sema.CallableSymbol) sema.CallableSymbol {
	key := copyKey{class, original, name, hidden, parametersFrom}
	if s, ok := copies.get(key); ok {
		return s
	}
	d := original.Data()
	st := mustStatus(original)
	if firjava.JavaMemberInfo(original) != nil && name != d.Id.Name && isConventionName(name) {
		st.Flags |= sema.StatusOperator
	}
	sig := *mustSignature(original)
	if parametersFrom != 0 {
		from := mustSignature(parametersFrom).ValueParameters
		ps := append([]sema.ValueParam(nil), sig.ValueParameters...)
		for i := range ps {
			if i < len(from) {
				ps[i].Type = from[i].Type
			}
		}
		sig.ValueParameters = ps
	}
	rt := mustReturnType(original)
	as, _ := d.Annotations.Get()
	c := sema.AllocCallable(sema.CallableFunction, sema.MemberCallableId(class.ClassId(), name), d.Origin, func(nd *sema.CallableData) {
		nd.TypeParameters = d.TypeParameters
		nd.DispatchReceiverType = DefaultType(class)
		nd.Status.Set(st)
		nd.Signature.Set(&sig)
		nd.ReturnType.Set(rt)
		nd.Annotations.Set(as)
		nd.Constant.Set(nil)
	})
	firjava.CopyMemberInfo(original, c)
	if hidden {
		hiddenNames.add(name)
		hiddenCopies.insertIfAbsent(c, struct{}{})
	}
	if initial == 0 {
		initial = original
	}
	initialSignature.insertIfAbsent(c, initial)
	return copies.insertIfAbsent(key, c)
}

// replaceWithWrapperSymbolIfNeeded is JavaClassUseSiteMemberScope.replaceWithWrapperSymbolIfNeeded:
// a Java method whose last parameter is a kotlin.coroutines.Continuation<T> is seen as suspend
// without that parameter, returning T (buildMaybeJavaFunctionCopy of the method).
func replaceWithWrapperSymbolIfNeeded(original sema.CallableSymbol) sema.CallableSymbol {
	if !isJavaOrEnhancement(original) {
		return original
	}
	d := original.Data()
	sig, ok := d.Signature.Get()
	if !ok || sig == nil || len(sig.ValueParameters) == 0 {
		return original
	}
	pt := sig.ValueParameters[len(sig.ValueParameters)-1].Type.LowerBoundIfFlexible()
	if classIdOf(pt) != sema.StandardClassIDs().Continuation {
		return original
	}
	args := pt.TypeArguments()
	if len(args) == 0 || args[0].IsStar() {
		return original
	}
	rt := args[0].Type
	if s, ok := suspendViews.get(original); ok {
		return s
	}
	st := mustStatus(original)
	st.Flags |= sema.StatusSuspend
	nsig := *sig
	nsig.ValueParameters = sig.ValueParameters[: len(sig.ValueParameters)-1 : len(sig.ValueParameters)-1]
	as, _ := d.Annotations.Get()
	view := sema.AllocCallable(sema.CallableFunction, d.Id, d.Origin, func(nd *sema.CallableData) {
		nd.TypeParameters = d.TypeParameters
		nd.DispatchReceiverType = d.DispatchReceiverType
		nd.DispatchClass = d.DispatchClass
		nd.Status.Set(st)
		nd.Signature.Set(&nsig)
		nd.ReturnType.Set(rt)
		nd.Annotations.Set(as)
		nd.Constant.Set(nil)
	})
	firjava.CopyMemberInfo(original, view)
	return suspendViews.insertIfAbsent(original, view)
}

// ----------------------------------------------------------------------------- JavaScopeUtils

func isJavaOrEnhancement(s sema.CallableSymbol) bool {
	return firjava.JavaMemberInfo(s) != nil || firjava.EnhancedMemberInfoOf(s) != nil || s.Data().Origin.IsJava()
}

// isBuiltinClass is FirClassLikeSymbol.isBuiltinClass().
func isBuiltinClass(env Env, s sema.CallableSymbol) bool {
	class := ContainingClassLookupTag(s)
	if class == 0 {
		return false
	}
	if c, ok := env.ClassSymbol(class); ok && c.Data().Origin.Kind == sema.OriginBuiltIns {
		return true
	}
	return class.Package().StartsWith(kotlinFq) && firjava.JavaToKotlin().IsMappedKotlinClass(class)
}

// firstOverriddenFunctionOrSelf is processOverriddenFunctionsAndSelf + predicate
// (firstOverriddenFunction).
func firstOverriddenFunctionOrSelf(scope TypeScope, f sema.CallableSymbol, predicate func(sema.CallableSymbol) bool) (sema.CallableSymbol, bool) {
	if predicate(f) {
		return f, true
	}
	var result sema.CallableSymbol
	ProcessAllOverridden(scope, OverriddenFunction, f, func(o sema.CallableSymbol) ProcessorAction {
		if predicate(o) {
			result = o
			return Stop
		}
		return Next
	})
	return result, result != 0
}

func (s *JavaClassUseSiteMemberScope) signatureOf(f sema.CallableSymbol) (string, bool) {
	class := ContainingClassLookupTag(f)
	if class == 0 {
		return "", false
	}
	return firjava.ComputeJvmSignature(s.ss.Env, class, f), true
}

// overriddenBuiltinWithDifferentJvmName is getOverriddenBuiltinWithDifferentJvmName for
// functions.
func (s *JavaClassUseSiteMemberScope) overriddenBuiltinWithDifferentJvmName(f sema.CallableSymbol, scope TypeScope) (sema.CallableSymbol, bool) {
	name := f.Name()
	if !firjava.IsSameAsRenamedInJvmBuiltin(name) && !firjava.IsBuiltinSpecialPropertyShortName(name) || f.Kind() != sema.CallableFunction {
		return 0, false
	}
	return firstOverriddenFunctionOrSelf(scope, f, func(o sema.CallableSymbol) bool {
		if !isBuiltinClass(s.ss.Env, o) {
			return false
		}
		sig, ok := s.signatureOf(o)
		if !ok {
			return false
		}
		_, ok = firjava.JvmNameOfRenamedBuiltIn(sig)
		return ok
	})
}

// jvmMethodNameIfSpecial is getJvmMethodNameIfSpecial for functions.
func (s *JavaClassUseSiteMemberScope) jvmMethodNameIfSpecial(f sema.CallableSymbol, scope TypeScope) (sema.Name, bool) {
	b, ok := s.overriddenBuiltinWithDifferentJvmName(f, scope)
	if !ok {
		return 0, false
	}
	sig, ok := s.signatureOf(b)
	if !ok {
		return 0, false
	}
	n, ok := firjava.JvmNameOfRenamedBuiltIn(sig)
	if !ok {
		return 0, false
	}
	return sema.NewName(n), true
}

// overriddenBuiltinWithErasedValueParameters is
// BuiltinMethodsWithSpecialGenericSignature.getOverriddenBuiltinFunctionWithErasedValueParametersInJava.
func (s *JavaClassUseSiteMemberScope) overriddenBuiltinWithErasedValueParameters(f sema.CallableSymbol, scope TypeScope) (sema.CallableSymbol, bool) {
	if !firjava.IsSameAsBuiltinMethodWithErasedValueParameters(f.Name()) {
		return 0, false
	}
	return firstOverriddenFunctionOrSelf(scope, f, func(o sema.CallableSymbol) bool {
		sig, ok := s.signatureOf(o)
		return ok && firjava.HasErasedValueParametersInJava(sig)
	})
}

// hasErasedParameters: overrides Collection.contains(Object), containsAll(Collection<?>) and
// the like.
func (s *JavaClassUseSiteMemberScope) hasErasedParameters(f sema.CallableSymbol) bool {
	if !isJavaOrEnhancement(f) {
		return false
	}
	sig, ok := f.Data().Signature.Get()
	if !ok || sig == nil || len(sig.ValueParameters) == 0 {
		return false
	}
	upper := sig.ValueParameters[0].Type.UpperBoundIfFlexible()
	if upper.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	for _, n := range firjava.ErasedCollectionParameterNames {
		if n == f.Name().String() {
			args := upper.TypeArguments()
			return upper.ClassId() == ids.Collection && len(args) == 1 && args[0].IsStar()
		}
	}
	return upper.ClassId() == ids.Any
}

func (s *JavaClassUseSiteMemberScope) descriptorWithoutReturn(f sema.CallableSymbol) string {
	var params []sema.TypeId
	if sig, ok := f.Data().Signature.Get(); ok && sig != nil {
		for _, p := range sig.ValueParameters {
			params = append(params, p.Type)
		}
	}
	return firjava.JvmDescriptorWithoutReturn(s.ss.Env, f.Name().String(), params)
}

// ------------------------------------------------------------------------- visibility

// isVisibleInCurrentClass is isVisibleInCurrentClass.
func (s *JavaClassUseSiteMemberScope) isVisibleInCurrentClass(f sema.CallableSymbol) bool {
	for _, pn := range PropertyNamesCandidatesByAccessorName(f.Name()) {
		if _, ok := s.callableNames[pn]; !ok {
			continue
		}
		for _, p := range s.entry(pn, OverriddenProperty).members {
			// propertySymbol !is FirPropertySymbol (synthetic properties are property symbols).
			if k := p.Kind(); k != sema.CallableProperty && k != sema.CallableSyntheticProperty {
				continue
			}
			if r := rawStatus(s.ss.Env, p); r.HasVisibility && r.Visibility == sema.Private {
				continue
			}
			if s.isOverriddenInClassBy(p, f) {
				return false
			}
		}
	}
	return !s.doesOverrideRenamedBuiltins(f) && !s.shouldBeVisibleAsOverrideOfBuiltinWithErasedValueParameters(f)
}

type accessorDescriptors struct {
	getter    string
	setter    string
	hasSetter bool
}

// isOverriddenInClassBy is FirPropertySymbol.isOverriddenInClassBy (accessor descriptors
// against the function's).
func (s *JavaClassUseSiteMemberScope) isOverriddenInClassBy(property, f sema.CallableSymbol) bool {
	d := property.Data()
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		return false
	}
	pt, ok := d.ReturnType.Get()
	if !ok {
		return false
	}
	st, _ := d.Status.Get()
	isVar := st.Has(sema.StatusIsVar)
	env := s.ss.Env
	// (getter descriptor, setter descriptor) pairs, without return types.
	var descs []accessorDescriptors
	if a, ok := SyntheticPropertyAccessors(property); ok {
		// FirSyntheticProperty: the descriptors of its Java accessors.
		if a.Getter == f || a.Setter == f {
			return true
		}
		if a.Getter == 0 {
			panic(fmt.Sprintf("memberscope: synthetic property %v without a getter", d.Id))
		}
		x := accessorDescriptors{getter: s.descriptorWithoutReturn(a.Getter)}
		if a.Setter != 0 {
			x.setter, x.hasSetter = s.descriptorWithoutReturn(a.Setter), true
		}
		descs = append(descs, x)
	} else {
		var receivers []sema.TypeId
		for _, p := range sig.ContextParameters {
			receivers = append(receivers, p.Type)
		}
		if sig.Receiver != 0 {
			receivers = append(receivers, sig.Receiver)
		}
		var getterNames []sema.Name
		if n, ok := s.builtinSpecialPropertyGetterName(property); ok {
			getterNames = []sema.Name{n}
		} else {
			getterNames = PossibleGetMethodNames(d.Id.Name)
		}
		for _, g := range getterNames {
			x := accessorDescriptors{getter: firjava.JvmDescriptorWithoutReturn(env, g.String(), receivers)}
			if isVar {
				x.setter = firjava.JvmDescriptorWithoutReturn(env, SetMethodName(g).String(), append(receivers[:len(receivers):len(receivers)], pt))
				x.hasSetter = true
			}
			descs = append(descs, x)
		}
	}
	current := s.descriptorWithoutReturn(f)
	ctx := ts.NewContext(env)
	getterMatches := false
	for _, x := range descs {
		if x.getter == current {
			if rt, ok := f.Data().ReturnType.Get(); ok && ts.IsSubtypeOfCtx(ctx, rt, pt, false) {
				getterMatches = true
				break
			}
		}
	}
	if getterMatches && !isVar {
		return true
	}
	setterMatches := false
	for _, x := range descs {
		if x.hasSetter && x.setter == current {
			setterMatches = true
		}
	}
	if !setterMatches {
		return false
	}
	// The function is one accessor of a var: it is the property's override only together with
	// the other accessor of this scope, of the same modality.
	useSite := accessorScope{useSite: true}
	var g, st2 sema.CallableSymbol
	var gok, sok bool
	if getterMatches {
		g, gok = f, true
		st2, sok = s.findSetterOverride(property, useSite)
	} else {
		g, gok = s.findGetterOverride(property, useSite)
		st2, sok = f, true
	}
	if gok != sok {
		return false
	}
	return !gok || Status(g).Modality == Status(st2).Modality
}

// builtinSpecialPropertyGetterName is getJvmMethodNameIfSpecial for properties
// (ClassicBuiltinSpecialProperties): size for Collection.size, keySet for Map.keys, ... found
// through the overridden properties.
func (s *JavaClassUseSiteMemberScope) builtinSpecialPropertyGetterName(property sema.CallableSymbol) (sema.Name, bool) {
	if !firjava.IsBuiltinSpecialPropertyShortName(property.Name()) {
		return 0, false
	}
	stack := []sema.CallableSymbol{UnwrapFakeOverrides(property)}
	seen := map[sema.CallableSymbol]bool{}
	for len(stack) > 0 {
		p := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[p] {
			continue
		}
		seen[p] = true
		class := ContainingClassLookupTag(p)
		if class == 0 {
			return 0, false
		}
		if n, ok := builtinSpecialPropertyJvmGetter(class.FqName().Child(p.Name()).String()); ok {
			return sema.NewName(n), true
		}
		sym, ok := s.ss.Env.ClassSymbol(class)
		if !ok {
			continue
		}
		scope := s.ss.UnsubstitutedScope(sym)
		scope.ProcessPropertiesByName(p.Name(), func(sema.CallableSymbol) {})
		for _, o := range GetDirectOverridden(scope, p, true) {
			stack = append(stack, UnwrapFakeOverrides(o))
		}
	}
	return 0, false
}

// doesOverrideRenamedBuiltins is doesOverrideRenamedBuiltins (e.g. remove(int) or intValue()).
func (s *JavaClassUseSiteMemberScope) doesOverrideRenamedBuiltins(f sema.CallableSymbol) bool {
	builtinName, ok := firjava.BuiltinFunctionNameByJvmName(f.Name())
	if !ok {
		return false
	}
	for _, g := range s.context.collectMembersGroupedByScope(builtinName, OverriddenFunction) {
		for _, b := range g.members {
			if _, ok := s.overriddenBuiltinWithDifferentJvmName(b, g.scope); ok && s.overrideChecker.IsOverriddenFunction(f, b) {
				return true
			}
		}
	}
	return false
}

// shouldBeVisibleAsOverrideOfBuiltinWithErasedValueParameters is
// shouldBeVisibleAsOverrideOfBuiltInWithErasedValueParameters.
func (s *JavaClassUseSiteMemberScope) shouldBeVisibleAsOverrideOfBuiltinWithErasedValueParameters(f sema.CallableSymbol) bool {
	if !firjava.IsSameAsBuiltinMethodWithErasedValueParameters(f.Name()) {
		return false
	}
	any := sema.StandardClassIDs().Any
	var candidates []sema.CallableSymbol
	for _, r := range s.context.collectIntersectionResultsForCallables(f.Name(), OverriddenFunction) {
		for _, m := range r.OverriddenMembers() {
			if sig, ok := m.Member.Data().Signature.Get(); ok && sig != nil {
				allAny := true
				for _, p := range sig.ValueParameters {
					if classIdOf(p.Type.LowerBoundIfFlexible()) != any {
						allAny = false
						break
					}
				}
				if allAny {
					continue
				}
			}
			if b, ok := s.overriddenBuiltinWithErasedValueParameters(m.Member, m.BaseScope); ok {
				candidates = append(candidates, b)
			}
		}
	}
	// The scope's own FirFunction.computeJvmDescriptor (includeReturnType = false by default)
	// shadows the top-level one here: String get(Object) of a Map<String, String>
	// implementation is hidden like V get(Object).
	descriptor := s.descriptorWithoutReturn(f)
	for _, c := range candidates {
		if s.descriptorWithoutReturn(c) == descriptor && s.hasErasedParameters(f) {
			return true
		}
	}
	return false
}

func (s *JavaClassUseSiteMemberScope) isInvisible(x sema.CallableSymbol) bool {
	return x.Kind() == sema.CallableFunction && !s.isVisibleInCurrentClass(x)
}

// isOverriddenFunctionInScope is JavaClassUseSiteMemberScope.isOverriddenFunction: a base whose
// Java form has erased value parameters is only overridden by a method with erased parameters.
func (s *JavaClassUseSiteMemberScope) isOverriddenFunctionInScope(candidate, base sema.CallableSymbol, baseScope TypeScope) bool {
	if !s.overrideChecker.IsOverriddenFunction(candidate, base) {
		return false
	}
	if baseScope == nil {
		return true
	}
	_, erased := s.overriddenBuiltinWithErasedValueParameters(base, baseScope)
	return !(erased && !s.hasErasedParameters(candidate))
}

// ------------------------------------------------------------------------- collection

// collectFunctions is collectFunctions.
func (s *JavaClassUseSiteMemberScope) collectFunctions(name sema.Name) *javaMembersEntry {
	e := &javaMembersEntry{}
	fromSupertypes := s.context.collectIntersectionResultsForCallables(name, OverriddenFunction)
	// collectDeclaredFunctions.
	for _, symbol := range s.declared(name) {
		if symbol.Kind() != sema.CallableFunction || !s.isVisibleInCurrentClass(symbol) {
			continue
		}
		var out results
		for _, r := range fromSupertypes {
			out = s.directOverriddenForDeclaredWithScopes(r, symbol, out)
		}
		e.directOverridden = append(e.directOverridden, declaredOverridden{symbol, out})
		// destination += symbol.replaceWithWrapperSymbolIfNeeded(): the suspend view replaces
		// the declared method, also as the declaration supertype members are overridden by
		// (explicitlyDeclaredFunctions).
		e.members = append(e.members, replaceWithWrapperSymbolIfNeeded(symbol))
	}
	declared := e.members[:len(e.members):len(e.members)]
	grouped := s.context.collectMembersGroupedByScope(name, OverriddenFunction)
	hasSuspend := false
	for _, g := range grouped {
		for _, m := range g.members {
			if st, ok := m.Data().Status.Get(); ok && st.Has(sema.StatusSuspend) {
				hasSuspend = true
			}
		}
	}
	if !firjava.IsSameAsRenamedInJvmBuiltin(name) && !firjava.IsSameAsBuiltinMethodWithErasedValueParameters(name) && !hasSuspend {
		for _, r := range fromSupertypes {
			e.members = s.collectNonOverridden(r, declared, e.members)
		}
		e.fromSupertypes = fromSupertypes
		return e
	}
	e.fromSupertypes = s.processSpecialFunctions(name, grouped, declared, e)
	seen := map[sema.CallableSymbol]bool{}
	kept := e.members[:0]
	for _, m := range e.members {
		if !seen[m] {
			seen[m] = true
			kept = append(kept, m)
		}
	}
	e.members = kept
	return e
}

func (s *JavaClassUseSiteMemberScope) directOverriddenForDeclaredWithScopes(r *ResultOfIntersection, declared sema.CallableSymbol, out results) results {
	if !r.IsIntersectionOverride() {
		if s.isOverriddenFunctionInScope(declared, r.rawChosen(), r.ScopeOfChosen()) {
			out = append(out, r)
		}
		return out
	}
	var overridden []MemberWithBaseScope
	nonOverridden := false
	for _, m := range r.OverriddenMembers() {
		if s.isOverriddenFunctionInScope(declared, m.Member, m.BaseScope) {
			overridden = append(overridden, m)
		} else {
			nonOverridden = true
		}
	}
	if !nonOverridden {
		return append(out, r)
	}
	if len(overridden) > 0 {
		out = append(out, s.context.convertGroupedCallablesToIntersectionResults(singletonGroups(overridden))...)
	}
	return out
}

// overriddenBy is getOverridden(explicitlyDeclared) (similarFunctionsOrBothProperties).
func (s *JavaClassUseSiteMemberScope) overriddenBy(base sema.CallableSymbol, declared []sema.CallableSymbol) bool {
	for _, d := range declared {
		if similarFunctionsOrBothProperties(s.overrideChecker, d, base) {
			return true
		}
	}
	return false
}

// collectNonOverridden is collectNonOverriddenDeclarations with isInvisible.
func (s *JavaClassUseSiteMemberScope) collectNonOverridden(r *ResultOfIntersection, declared, dst []sema.CallableSymbol) []sema.CallableSymbol {
	if !r.IsIntersectionOverride() {
		if !s.isInvisible(r.rawChosen()) && !s.overriddenBy(r.rawChosen(), declared) {
			dst = append(dst, r.rawChosen())
		}
		return dst
	}
	var visible []MemberWithBaseScope
	other := false
	for _, m := range r.OverriddenMembers() {
		if !s.isInvisible(m.Member) && !s.overriddenBy(m.Member, declared) {
			visible = append(visible, m)
		} else {
			other = true
		}
	}
	switch {
	case !other:
		dst = append(dst, r.ChosenSymbol())
	case len(visible) > 0:
		for _, x := range s.context.convertGroupedCallablesToIntersectionResults(singletonGroups(visible)) {
			dst = append(dst, x.ChosenSymbol())
		}
	}
	return dst
}

// someSymbolFromSupertype is extractSomeSymbolFromSuperType.
func someSymbolFromSupertype(r *ResultOfIntersection) sema.CallableSymbol {
	if r.IsIntersectionOverride() {
		return r.more.mostSpecific[0].Member
	}
	return r.rawChosen()
}

func setOverrides(e *javaMembersEntry, symbol sema.CallableSymbol, overridden results) {
	kept := e.directOverridden[:0]
	for _, d := range e.directOverridden {
		if d.symbol != symbol {
			kept = append(kept, d)
		}
	}
	e.directOverridden = append(kept, declaredOverridden{symbol, overridden})
}

// processSpecialFunctions is processSpecialFunctions; returns the results from supertypes kept
// for the name.
func (s *JavaClassUseSiteMemberScope) processSpecialFunctions(name sema.Name, grouped []scopeMembers, declared []sema.CallableSymbol, e *javaMembersEntry) results {
	var saved results
	// doesOverride of K1 ignores return types (KT-62197).
	special := NewJavaOverrideChecker(s.ss.Env, s.superTypeScopes, true, false)
	for _, r := range s.context.convertGroupedCallablesToIntersectionResults(grouped) {
		some := someSymbolFromSupertype(r)
		var explicitly sema.CallableSymbol
		for _, d := range declared {
			if special.IsOverriddenFunction(d, some) {
				explicitly = d
				break
			}
		}
		if s.processOverridesForFunctionsWithDifferentJvmName(some, explicitly, name, r, e, &saved) {
			continue
		}
		if s.processOverridesForFunctionsWithErasedValueParameter(name, e, r, explicitly) {
			continue
		}
		if explicitly == 0 {
			chosen := r.ChosenSymbol()
			if s.isInvisible(chosen) {
				continue
			}
			e.members = append(e.members, chosen)
			saved = append(saved, r)
		} else {
			e.members = append(e.members, explicitly)
			setOverrides(e, explicitly, results{r})
		}
	}
	return saved
}

// processOverridesForFunctionsWithErasedValueParameter is
// processOverridesForFunctionsWithErasedValueParameter.
func (s *JavaClassUseSiteMemberScope) processOverridesForFunctionsWithErasedValueParameter(name sema.Name, e *javaMembersEntry, r *ResultOfIntersection, explicitly sema.CallableSymbol) bool {
	var relevant sema.CallableSymbol
	for _, m := range r.OverriddenMembers() {
		if _, ok := s.overriddenBuiltinWithErasedValueParameters(m.Member, m.BaseScope); ok {
			relevant = m.Member
			break
		}
	}
	if relevant == 0 {
		return false
	}
	unwrapped := UnwrapFakeOverrides(relevant)
	if i, ok := InitialSignature(unwrapped); ok {
		unwrapped = i
	}
	symbol, ok := s.erasedIfDeclaredFunctionParametersAreErased(name, explicitly, relevant, unwrapped)
	if !ok {
		symbol, ok = s.erasedIfInheritedFunctionParametersAreErased(name, relevant, unwrapped)
	}
	if !ok {
		return false
	}
	e.members = append(e.members, symbol)
	setOverrides(e, symbol, results{r})
	return true
}

// erasedIfDeclaredFunctionParametersAreErased is
// processOverridesForFunctionsWithErasedValueParameterIfDeclaredFunctionParametersAreErased.
func (s *JavaClassUseSiteMemberScope) erasedIfDeclaredFunctionParametersAreErased(name sema.Name, explicitly, relevant, unwrapped sema.CallableSymbol) (sema.CallableSymbol, bool) {
	ud := s.descriptorWithoutReturn(unwrapped)
	var erasedDeclared sema.CallableSymbol
	for _, d := range s.declared(name) {
		if d.Kind() == sema.CallableFunction && s.descriptorWithoutReturn(d) == ud && s.hasErasedParameters(d) && s.overrideChecker.doesReturnTypesHaveSameKind(unwrapped, d) {
			erasedDeclared = d
			break
		}
	}
	if erasedDeclared == 0 {
		return 0, false
	}
	// createDeclaredFunctionCopyWithParameterTypesFromSupertype: no copy when the supertype's
	// parameters are all Any.
	sig, ok := relevant.Data().Signature.Get()
	if !ok || sig == nil {
		return 0, false
	}
	allAny := true
	for _, p := range sig.ValueParameters {
		if classIdOf(p.Type.LowerBoundIfFlexible()) != sema.StandardClassIDs().Any {
			allAny = false
			break
		}
	}
	if allAny {
		return 0, false
	}
	unerased := copyFunction(s.Class, erasedDeclared, name, false, relevant, erasedDeclared)
	if explicitly != 0 && s.overrideChecker.IsOverriddenFunction(unerased, explicitly) {
		return copyFunction(s.Class, explicitly, name, true, 0, erasedDeclared), true
	}
	return unerased, true
}

// erasedIfInheritedFunctionParametersAreErased is
// processOverridesForFunctionsWithErasedValueParameterIfInheritedFunctionParametersAreErased.
func (s *JavaClassUseSiteMemberScope) erasedIfInheritedFunctionParametersAreErased(name sema.Name, relevant, unwrapped sema.CallableSymbol) (sema.CallableSymbol, bool) {
	if !s.hasErasedParameters(unwrapped) {
		return 0, false
	}
	rd := s.descriptorWithoutReturn(relevant)
	for _, d := range s.declared(name) {
		if d.Kind() == sema.CallableFunction && s.descriptorWithoutReturn(d) == rd && !s.hasErasedParameters(d) && s.overrideChecker.doesReturnTypesHaveSameKind(unwrapped, d) {
			if s.overrideChecker.IsOverriddenFunction(d, relevant) {
				return copyFunction(s.Class, relevant, name, true, 0, 0), true
			}
			return relevant, true
		}
	}
	return 0, false
}

// processOverridesForFunctionsWithDifferentJvmName is processOverridesForFunctionsWithDifferentJvmName.
func (s *JavaClassUseSiteMemberScope) processOverridesForFunctionsWithDifferentJvmName(someWithNaturalName, explicitlyDeclaredWithNaturalName sema.CallableSymbol,
	naturalName sema.Name, r *ResultOfIntersection, e *javaMembersEntry, saved *results) bool {
	var jvmName sema.Name
	found := false
	for _, m := range r.OverriddenMembers() {
		if n, ok := s.jvmMethodNameIfSpecial(m.Member, m.BaseScope); ok {
			jvmName, found = n, true
			break
		}
	}
	if !found {
		return false
	}
	var renamedBuiltin, nonBuiltin []MemberWithBaseScope
	for _, m := range r.OverriddenMembers() {
		if n, ok := s.jvmMethodNameIfSpecial(m.Member, m.BaseScope); ok && n == jvmName {
			renamedBuiltin = append(renamedBuiltin, m)
		} else {
			nonBuiltin = append(nonBuiltin, m)
		}
	}
	var declaredWithJvmName sema.CallableSymbol
	for _, d := range s.declared(jvmName) {
		if d.Kind() == sema.CallableFunction && s.overrideChecker.IsOverriddenFunction(d, someWithNaturalName) {
			declaredWithJvmName = d
			break
		}
	}
	var withJvm *ResultOfIntersection
	for _, x := range s.context.collectIntersectionResultsForCallables(jvmName, OverriddenFunction) {
		if similarFunctionsOrBothProperties(s.overrideChecker, someSymbolFromSupertype(x), someWithNaturalName) {
			withJvm = x
			break
		}
	}
	var naturalOrRenamed results
	switch {
	case withJvm != nil:
		byScope := singletonGroups(renamedBuiltin)
		for _, m := range withJvm.OverriddenMembers() {
			byScope = append(byScope, scopeMembers{m.BaseScope, []sema.CallableSymbol{copyFunction(s.Class, m.Member, naturalName, false, 0, 0)}})
		}
		naturalOrRenamed = s.context.convertGroupedCallablesToIntersectionResults(byScope)
	case len(nonBuiltin) == 0:
		naturalOrRenamed = results{r}
	default:
		naturalOrRenamed = s.context.convertGroupedCallablesToIntersectionResults(singletonGroups(renamedBuiltin))
	}
	naturalNameExists := explicitlyDeclaredWithNaturalName != 0 || len(nonBuiltin) > 0
	if declaredWithJvmName != 0 {
		// charAt(Int): Char declared: its copy get(Int): Char (hidden if another get exists).
		renamed := copyFunction(s.Class, declaredWithJvmName, naturalName, naturalNameExists, 0, 0)
		e.members = append(e.members, renamed)
		setOverrides(e, renamed, naturalOrRenamed)
	}
	switch {
	case naturalNameExists:
		nb := s.context.convertGroupedCallablesToIntersectionResults(singletonGroups(nonBuiltin))
		if explicitlyDeclaredWithNaturalName != 0 {
			overrides := nb
			if declaredWithJvmName == 0 {
				overrides = naturalOrRenamed
			}
			setOverrides(e, explicitlyDeclaredWithNaturalName, overrides)
		} else if len(nb) > 0 {
			chosen := nb[0].ChosenSymbol()
			e.members = append(e.members, chosen)
			if nb[0].IsIntersectionOverride() {
				setOverrides(e, chosen, nb)
			}
		}
	case declaredWithJvmName == 0:
		for _, x := range naturalOrRenamed {
			e.members = append(e.members, x.ChosenSymbol())
		}
		*saved = append(*saved, naturalOrRenamed...)
	}
	return true
}

// builtinSpecialPropertyJvmGetter is BuiltinSpecialProperties.PROPERTY_FQ_NAME_TO_JVM_GETTER_NAME_MAP.
func builtinSpecialPropertyJvmGetter(fq string) (string, bool) {
	switch fq {
	case "kotlin.Enum.name":
		return "name", true
	case "kotlin.Enum.ordinal":
		return "ordinal", true
	case "kotlin.collections.Collection.size", "kotlin.collections.Map.size":
		return "size", true
	case "kotlin.CharSequence.length":
		return "length", true
	case "kotlin.collections.Map.keys":
		return "keySet", true
	case "kotlin.collections.Map.values":
		return "values", true
	case "kotlin.collections.Map.entries":
		return "entrySet", true
	case "kotlin.concurrent.atomics.AtomicIntArray.size", "kotlin.concurrent.atomics.AtomicLongArray.size", "kotlin.concurrent.atomics.AtomicArray.size":
		return "length", true
	}
	return "", false
}
