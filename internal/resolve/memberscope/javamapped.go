package memberscope

// Port of JvmMappedScope, FirJvmPlatformDeclarationFilter and JvmMappedScopes.kt via
// crates/kestrel_resolve/src/java/mapped.rs. wrapScopeWithJvmMapped decorates the declared member
// scope of a built-in class mapped to a JDK class (kotlin.String <-> java.lang.String,
// kotlin.collections.List <-> java.util.List, ...) with the JDK members Kotlin code may call
// (chars(), stream(), ...), hiding the ones listed in JvmBuiltInsSignatures. Hidden members keep
// their status in HiddenEverywhereBesideSuperCallsStatus.

import (
	"strings"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// JdkMemberStatus is JvmMappedScope.JDKMemberStatus / HiddenEverywhereBesideSuperCallsStatus.
type JdkMemberStatus uint8

const (
	JdkHidden JdkMemberStatus = iota + 1
	JdkVisible
	JdkDrop
	JdkHiddenInDeclaringClassOnly
	// JdkHiddenFake is HIDDEN_FAKE: List.getFirst/getLast on JDKs before 21 (KT-65440).
	JdkHiddenFake
)

var jdkMemberStatuses shardedMap[sema.CallableSymbol, JdkMemberStatus]

// HiddenEverywhereBesideSuperCallsStatus is hiddenEverywhereBesideSuperCallsStatus of a member
// created by a JVM-mapped scope (false for visible members and other symbols).
func HiddenEverywhereBesideSuperCallsStatus(s sema.CallableSymbol) (JdkMemberStatus, bool) {
	st, ok := jdkMemberStatuses.get(s)
	return st, ok && st != JdkVisible
}

// CallToPotentiallyHiddenSymbolResult is CallToPotentiallyHiddenSymbolResult.
type CallToPotentiallyHiddenSymbolResult uint8

const (
	CallHidden CallToPotentiallyHiddenSymbolResult = iota
	CallVisible
	CallVisibleWithDeprecation
)

// HiddenStatusOfCall is hiddenStatusOfCall: whether a call of s (isCallToOverride: s is
// overridden by the called symbol) is hidden, visible, or visible with the deprecation of
// KT-65440 (List.getFirst and other JDK members Kotlin hides in their declaring class).
func HiddenStatusOfCall(s sema.CallableSymbol, isSuperCall, isCallToOverride bool) CallToPotentiallyHiddenSymbolResult {
	// isHiddenToOvercomeSignatureClash (fake overrides copy the attribute of their original).
	if IsHiddenToOvercomeSignatureClash(UnwrapFakeOverrides(s)) {
		return CallHidden
	}
	st, ok := HiddenEverywhereBesideSuperCallsStatus(OriginalOrSelf(s))
	if !ok {
		return CallVisible
	}
	switch st {
	case JdkHidden:
		if isSuperCall {
			return CallVisible
		}
		return CallHidden
	case JdkHiddenInDeclaringClassOnly:
		if isSuperCall || isCallToOverride {
			return CallVisibleWithDeprecation
		}
		return CallHidden
	case JdkHiddenFake:
		if isCallToOverride {
			return CallVisibleWithDeprecation
		}
		return CallHidden
	}
	return CallVisible
}

// wrapScopeWithJvmMapped is wrapScopeWithJvmMapped.
func (ss *ScopeSession) wrapScopeWithJvmMapped(c sema.ClassSymbol, declared NamesAwareScope, filterOutJvmPlatformDeclarations bool) NamesAwareScope {
	id := c.ClassId()
	javaId, ok := firjava.JavaToKotlin().MapKotlinToJava(id.FqName())
	if !ok {
		return declared
	}
	javaClass, ok := ss.Env.ClassSymbol(javaId)
	if !ok || javaClass.Data().Like.Tag != sema.LikeClass {
		return declared
	}
	if _, ok := sema.FunctionTypeKindOf(id); ok || id == sema.StandardClassIDs().Any {
		return declared
	}
	var javaScope TypeScope
	if javaClass.Data().Origin.IsJava() {
		javaScope = ss.javaUseSiteMemberScope(javaClass)
	} else {
		javaScope = ss.UnsubstitutedScope(javaClass)
	}
	return newJvmMappedScope(ss, c, javaClass, declared, javaScope, filterOutJvmPlatformDeclarations)
}

// JvmMappedScope is JvmMappedScope.
type JvmMappedScope struct {
	baseScope
	ss                               *ScopeSession
	kotlinClass, javaClass           sema.ClassSymbol
	declared                         NamesAwareScope
	javaScope                        TypeScope
	filterOutJvmPlatformDeclarations bool
	substitutor                      *Substitutor
	isMutableContainer, isList       bool
	isFinal                          bool
	allJavaMappedSuperClassIds       []sema.ClassId
	callableNames                    NameSet
	// mapped is FirMappedSymbolStorage: JDK member -> mapped copy.
	mapped      smallMap[sema.CallableSymbol, sema.CallableSymbol]
	hiddenFakes smallMap[sema.Name, sema.CallableSymbol]
}

func newJvmMappedScope(ss *ScopeSession, kotlinClass, javaClass sema.ClassSymbol, declared NamesAwareScope, javaScope TypeScope, filter bool) *JvmMappedScope {
	m := firjava.JavaToKotlin()
	jps, kps := javaClass.Data().TypeParameters, kotlinClass.Data().TypeParameters
	var substitution []ts.ParamSubstitution
	for i := 0; i < len(jps) && i < len(kps); i++ {
		substitution = append(substitution, ts.ParamSubstitution{Param: jps[i], Type: sema.TypeParameterType(kps[i], false)})
	}
	s := &JvmMappedScope{ss: ss, kotlinClass: kotlinClass, javaClass: javaClass, declared: declared, javaScope: javaScope,
		filterOutJvmPlatformDeclarations: filter, substitutor: SubstitutorByMap(substitution, false),
		isMutableContainer: m.IsMutable(kotlinClass.ClassId().FqName()), isList: kotlinClass.ClassId() == sema.StandardClassIDs().List}
	if st, ok := kotlinClass.Data().Status.Get(); ok && st.Modality == sema.Final {
		s.isFinal = true
	}
	// lookupSuperTypes(deep = true) of the Java class, mapped back to Java names.
	s.allJavaMappedSuperClassIds = []sema.ClassId{javaClass.ClassId()}
	stack := []sema.ClassSymbol{javaClass}
	seen := map[sema.ClassSymbol]bool{javaClass: true}
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		sts, _ := c.Data().Supertypes.Get()
		for _, t := range sts {
			if t.Kind() != sema.KClass {
				continue
			}
			id := t.ClassId()
			mapped := id
			if j, ok := m.MapKotlinToJava(id.FqName()); ok {
				mapped = j
			}
			if !containsClassId(s.allJavaMappedSuperClassIds, mapped) {
				s.allJavaMappedSuperClassIds = append(s.allJavaMappedSuperClassIds, mapped)
			}
			if sc, ok := ss.Env.ClassSymbol(id); ok && !seen[sc] {
				seen[sc] = true
				stack = append(stack, sc)
			}
		}
	}
	s.callableNames = NameSet{}
	for n := range declared.CallableNames() {
		s.callableNames[n] = struct{}{}
	}
	if s.isFinal {
		prefix := javaClass.ClassId().String()
		sigs := firjava.JvmBuiltInsSignatures()
		for _, x := range sigs.VisibleMethodSignaturesList {
			if sigs.MutableMethodSignatures[x] == s.isMutableContainer && strings.HasPrefix(x, prefix) {
				rest := x[len(prefix)+1:]
				s.callableNames[sema.NewName(rest[:strings.IndexByte(rest, '(')])] = struct{}{}
			}
		}
	} else {
		for n := range javaScope.CallableNames() {
			s.callableNames[n] = struct{}{}
		}
	}
	if s.isList {
		s.callableNames[sema.NewName("getFirst")] = struct{}{}
		s.callableNames[sema.NewName("getLast")] = struct{}{}
	}
	return s
}

func containsClassId(ids []sema.ClassId, id sema.ClassId) bool {
	for _, x := range ids {
		if x == id {
			return true
		}
	}
	return false
}

func (s *JvmMappedScope) descriptor(f sema.CallableSymbol) string {
	return firjava.ComputeJvmDescriptor(s.ss.Env, f)
}

// isFunctionAvailable is FirJvmPlatformDeclarationFilter.isFunctionAvailable.
func (s *JvmMappedScope) isFunctionAvailable(f sema.CallableSymbol) bool {
	if !hasAnnotation(f, platformDependentId) {
		return true
	}
	d := s.descriptor(f)
	found := false
	s.javaScope.ProcessFunctionsByName(f.Name(), func(j sema.CallableSymbol) { found = found || s.descriptor(j) == d })
	return found
}

// jdkMethodStatus is getJdkMethodStatus.
func (s *JvmMappedScope) jdkMethodStatus(descriptor string) JdkMemberStatus {
	sigs := firjava.JvmBuiltInsSignatures()
	for _, c := range s.allJavaMappedSuperClassIds {
		x := firjava.JvmSignature(c, descriptor)
		switch {
		case sigs.HiddenMethodSignatures[x]:
			return JdkHidden
		case sigs.VisibleMethodSignatures[x]:
			return JdkVisible
		case sigs.DropListMethodSignatures[x]:
			return JdkDrop
		}
	}
	return JdkHiddenInDeclaringClassOnly
}

func (s *JvmMappedScope) isDeclaredInMappedJavaClass(x sema.CallableSymbol) bool {
	return !IsFromSupertypes(x) && ContainingClassLookupTag(x) == s.javaClass.ClassId()
}

// isOverrideOfKotlinBuiltinPropertyGetter is isOverrideOfKotlinBuiltinPropertyGetter.
func (s *JvmMappedScope) isOverrideOfKotlinBuiltinPropertyGetter(x sema.CallableSymbol) bool {
	if sig, ok := x.Data().Signature.Get(); ok && sig != nil && len(sig.ValueParameters) > 0 {
		return false
	}
	if firjava.IsBuiltinSpecialGetterFqName(s.javaClass.ClassId().FqName().Child(x.Name())) {
		return true
	}
	for _, n := range PropertyNamesCandidatesByAccessorName(x.Name()) {
		if _, ok := s.declared.CallableNames()[n]; !ok {
			continue
		}
		any := false
		s.declared.ProcessPropertiesByName(n, func(sema.CallableSymbol) { any = true })
		if any {
			return true
		}
	}
	return false
}

// isMutabilityViolation is isMutabilityViolation.
func (s *JvmMappedScope) isMutabilityViolation(x sema.CallableSymbol, descriptor string) bool {
	if firjava.JvmBuiltInsSignatures().MutableMethodSignatures[firjava.JvmSignature(s.javaClass.ClassId(), descriptor)] != s.isMutableContainer {
		return true
	}
	return AnyOverriddenOf(s.javaScope, OverriddenFunction, x, func(o sema.CallableSymbol) bool {
		c := ContainingClassLookupTag(o)
		return !IsFromSupertypes(o) && c != 0 && firjava.JavaToKotlin().IsMutable(c.FqName())
	})
}

// mappedFunction is createMappedFunction (FirFakeOverrideGenerator.createCopyForFirFunction).
func (s *JvmMappedScope) mappedFunction(x sema.CallableSymbol, status JdkMemberStatus) sema.CallableSymbol {
	return s.mapped.getOrInsertWith(x, func() sema.CallableSymbol {
		ctx := typeContext(s.ss.Env)
		subst := func(t sema.TypeId) sema.TypeId { return s.substitutor.SubstituteOrSelf(ctx, t) }
		d := x.Data()
		sig := *mustSignature(x)
		ps := append([]sema.ValueParam(nil), sig.ValueParameters...)
		for i := range ps {
			ps[i].Type = subst(ps[i].Type)
			if ps[i].VarargElement != 0 {
				ps[i].VarargElement = subst(ps[i].VarargElement)
			}
		}
		sig.ValueParameters = ps
		st := mustStatus(x)
		rt := subst(mustReturnType(x))
		as, _ := d.Annotations.Get()
		n := sema.AllocCallable(d.Kind, sema.MemberCallableId(s.kotlinClass.ClassId(), x.Name()), d.Origin, func(nd *sema.CallableData) {
			nd.TypeParameters = d.TypeParameters
			if d.Kind != sema.CallableConstructor {
				nd.DispatchReceiverType = DefaultType(s.kotlinClass)
			}
			nd.Original = x
			nd.Status.Set(st)
			nd.Signature.Set(&sig)
			nd.ReturnType.Set(rt)
			nd.Annotations.Set(as)
			nd.Constant.Set(nil)
		})
		if status != JdkVisible {
			hiddenNames.add(x.Name())
		}
		jdkMemberStatuses.insertIfAbsent(n, status)
		return n
	})
}

// hiddenFakeFunction is createHiddenFakeFunction.
func (s *JvmMappedScope) hiddenFakeFunction(name sema.Name) sema.CallableSymbol {
	return s.hiddenFakes.getOrInsertWith(name, func() sema.CallableSymbol {
		var rt sema.TypeId
		if ps := s.kotlinClass.Data().TypeParameters; len(ps) > 0 {
			rt = sema.TypeParameterType(ps[0], false)
		} else {
			rt = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "No type parameter found"})
		}
		f := sema.AllocCallable(sema.CallableFunction, sema.MemberCallableId(s.kotlinClass.ClassId(), name), s.kotlinClass.Data().Origin, func(d *sema.CallableData) {
			d.DispatchReceiverType = DefaultType(s.kotlinClass)
			d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Open})
			d.Signature.Set(&sema.Signature{})
			d.ReturnType.Set(rt)
			d.Annotations.Set(nil)
			d.Constant.Set(nil)
		})
		hiddenNames.add(name)
		jdkMemberStatuses.insertIfAbsent(f, JdkHiddenFake)
		return f
	})
}

func isPublicAPI(s sema.CallableSymbol) bool {
	st, ok := s.Data().Status.Get()
	return ok && (st.Visibility == sema.Public || st.Visibility == sema.Protected || st.Visibility == sema.ProtectedAndPackage)
}

func (s *JvmMappedScope) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	var declared []sema.CallableSymbol
	s.declared.ProcessFunctionsByName(name, func(x sema.CallableSymbol) {
		if !s.filterOutJvmPlatformDeclarations || s.isFunctionAvailable(x) {
			declared = append(declared, x)
			p(x)
		}
	})
	var declaredSignatures []string
	haveSignatures := false
	needsHiddenFake := s.isList && (name.String() == "getFirst" || name.String() == "getLast")
	var jdk []sema.CallableSymbol
	s.javaScope.ProcessFunctionsByName(name, func(x sema.CallableSymbol) { jdk = append(jdk, x) })
	sigs := firjava.JvmBuiltInsSignatures()
	for _, x := range jdk {
		if !s.isDeclaredInMappedJavaClass(x) || !isPublicAPI(x) {
			continue
		}
		descriptor := s.descriptor(x)
		if !haveSignatures {
			haveSignatures = true
			for _, d := range declared {
				declaredSignatures = append(declaredSignatures, s.descriptor(d))
			}
			if mutable, ok := firjava.JavaToKotlin().ReadOnlyToMutable(s.kotlinClass.ClassId()); ok {
				if m, ok := s.ss.Env.ClassSymbol(mutable); ok {
					s.ss.DeclaredMemberScope(m).ProcessFunctionsByName(name, func(f sema.CallableSymbol) { declaredSignatures = append(declaredSignatures, s.descriptor(f)) })
				}
			}
		}
		if containsString(declaredSignatures, descriptor) {
			continue
		}
		if firjava.IsJvmSignatureForRenamedBuiltIn(firjava.JvmSignature(s.javaClass.ClassId(), descriptor)) || s.isOverrideOfKotlinBuiltinPropertyGetter(x) {
			continue
		}
		// Overrides of members declared in built-ins (contains(Object) loaded as contains(E))
		// are not additional JDK members.
		if AnyOverriddenOf(s.javaScope, OverriddenFunction, x, func(o sema.CallableSymbol) bool {
			k := o.Data().Origin.Kind
			return k == sema.OriginBuiltIns || k == sema.OriginLibrary
		}) {
			continue
		}
		if s.isMutabilityViolation(x, descriptor) {
			continue
		}
		status := s.jdkMethodStatus(descriptor)
		if status == JdkDrop || ((status == JdkHidden || status == JdkHiddenInDeclaringClassOnly) && s.isFinal) {
			continue
		}
		mapped := s.mappedFunction(x, status)
		if needsHiddenFake {
			for _, c := range s.allJavaMappedSuperClassIds {
				if sigs.DeprecatedListMethods[firjava.JvmSignature(c, descriptor)] {
					needsHiddenFake = false
					break
				}
			}
		}
		p(mapped)
	}
	if needsHiddenFake {
		p(s.hiddenFakeFunction(name))
	}
}

func containsString(xs []string, x string) bool {
	for _, y := range xs {
		if y == x {
			return true
		}
	}
	return false
}

func (s *JvmMappedScope) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.declared.ProcessPropertiesByName(name, p)
}

func (s *JvmMappedScope) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	var kotlinCtors []sema.CallableSymbol
	s.declared.ProcessDeclaredConstructors(func(c sema.CallableSymbol) { kotlinCtors = append(kotlinCtors, c) })
	ctx := typeContext(s.ss.Env)
	var javaCtors []sema.CallableSymbol
	s.javaScope.ProcessDeclaredConstructors(func(c sema.CallableSymbol) { javaCtors = append(javaCtors, c) })
	deprecated := sema.StandardClassIDs().Annotations.Deprecated
	sigs := firjava.JvmBuiltInsSignatures()
	for _, j := range javaCtors {
		if !isPublicAPI(j) || hasAnnotation(j, deprecated) {
			continue
		}
		if !sigs.VisibleConstructorSignatures[firjava.JvmSignature(s.javaClass.ClassId(), s.descriptor(j))] {
			continue
		}
		params := mustSignature(j).ValueParameters
		if len(params) == 1 && classIdOf(params[0].Type.LowerBoundIfFlexible()) == s.kotlinClass.ClassId() {
			continue
		}
		shadowed := false
		for _, k := range kotlinCtors {
			kp := mustSignature(k).ValueParameters
			if len(kp) != len(params) {
				continue
			}
			all := true
			for i := range kp {
				if !ts.EqualTypesCtx(ctx, kp[i].Type, params[i].Type, false, false) {
					all = false
					break
				}
			}
			if all {
				shadowed = true
				break
			}
		}
		if !shadowed {
			p(s.mappedFunction(j, JdkVisible))
		}
	}
	for _, k := range kotlinCtors {
		p(k)
	}
}

func (s *JvmMappedScope) ProcessClassifiersByNameWithSubstitution(name sema.Name, p func(ClassifierSymbol, *Substitutor)) {
	s.declared.ProcessClassifiersByNameWithSubstitution(name, p)
}
func (s *JvmMappedScope) CallableNames() NameSet   { return s.callableNames }
func (s *JvmMappedScope) ClassifierNames() NameSet { return s.declared.ClassifierNames() }
func (s *JvmMappedScope) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return None
}
func (s *JvmMappedScope) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol, func(sema.CallableSymbol, TypeScope) ProcessorAction) ProcessorAction {
	return None
}
func (s *JvmMappedScope) Describe() string {
	return "JVM mapped scope for " + FirClassIdString(s.kotlinClass.ClassId())
}
