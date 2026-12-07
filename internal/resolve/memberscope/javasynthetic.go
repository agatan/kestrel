package memberscope

// Port of the accessor naming conventions (FirJavaSyntheticNamesProvider, propertiesConventionUtil.kt,
// JvmAbi.kt) and the synthetic property symbols of Synthetics.kt via
// crates/kestrel_resolve/src/java/synthetic.rs. A synthetic property is a SyntheticProperty symbol
// with origin Synthetic(JavaSyntheticProperty), its getter (and setter) as accessors and
// Original = the getter. Symbols are cached per (session, getter, setter), so the same
// accessors always yield the same property.

import (
	"fmt"
	"math"
	"strings"
	"unicode"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
)

func isUpperASCII(b byte) bool { return 'A' <= b && b <= 'Z' }

// DecapitalizeSmart is decapitalizeSmartForCompiler(asciiOnly = true).
func DecapitalizeSmart(s string) string {
	if s == "" || !isUpperASCII(s[0]) {
		return s
	}
	if len(s) == 1 || !isUpperASCII(s[1]) {
		return strings.ToLower(s[:1]) + s[1:]
	}
	firstLower := -1
	for i := 0; i < len(s); i++ {
		if !isUpperASCII(s[i]) {
			firstLower = i
			break
		}
	}
	if firstLower < 0 {
		return asciiLower(s)
	}
	second := firstLower - 1
	return asciiLower(s[:second]) + s[second:]
}

func asciiLower(s string) string {
	b := []byte(s)
	for i, c := range b {
		if isUpperASCII(c) {
			b[i] = c + ('a' - 'A')
		}
	}
	return string(b)
}

func asciiUpper(s string) string {
	b := []byte(s)
	for i, c := range b {
		if isLowerASCII(c) {
			b[i] = c - ('a' - 'A')
		}
	}
	return string(b)
}

// capitalizeFirstWord is capitalizeFirstWord(asciiOnly = true).
func capitalizeFirstWord(s string) string {
	for i := 1; i < len(s); i++ {
		if !isLowerASCII(s[i]) {
			return asciiUpper(s[:i]) + s[i:]
		}
	}
	return asciiUpper(s)
}

// StartsWithIsPrefix is JvmAbi.startsWithIsPrefix.
func StartsWithIsPrefix(name string) bool {
	return strings.HasPrefix(name, "is") && len(name) > 2 && !isLowerASCII(name[2])
}

// isValidIdentifier is Name.isValidIdentifier.
func isValidIdentifier(s string) bool {
	return s != "" && !strings.ContainsAny(s, "./\\<>:;[]")
}

// propertyNameFromAccessor is propertyNameFromAccessorMethodName.
func propertyNameFromAccessor(method sema.Name, prefix string, removePrefix bool, addPrefix string) (sema.Name, bool) {
	if method.IsSpecial() {
		return 0, false
	}
	id := method.String()
	rest, ok := strings.CutPrefix(id, prefix)
	if !ok || rest == "" || isLowerASCII(rest[0]) {
		return 0, false
	}
	if addPrefix != "" {
		return sema.NewName(addPrefix + rest), true
	}
	if !removePrefix {
		return method, true
	}
	name := DecapitalizeSmart(rest)
	if !isValidIdentifier(name) {
		return 0, false
	}
	return sema.NewName(name), true
}

// PropertyNameByGetMethodName is propertyNameByGetMethodName.
func PropertyNameByGetMethodName(method sema.Name) (sema.Name, bool) {
	if n, ok := propertyNameFromAccessor(method, "get", true, ""); ok {
		return n, true
	}
	return propertyNameFromAccessor(method, "is", false, "")
}

// PropertyNamesBySetMethodName is propertyNamesBySetMethodName.
func PropertyNamesBySetMethodName(method sema.Name) []sema.Name {
	var out []sema.Name
	if n, ok := propertyNameFromAccessor(method, "set", true, ""); ok {
		out = append(out, n)
	}
	if n, ok := propertyNameFromAccessor(method, "set", true, "is"); ok {
		out = append(out, n)
	}
	return out
}

var getMethodNamesMemo, propertyNameCandidatesMemo shardedMap[sema.Name, []sema.Name]

// PossibleGetMethodNames is possibleGetMethodNames (memoized: asked for every property lookup
// through a Java class scope).
func PossibleGetMethodNames(property sema.Name) []sema.Name {
	return getMethodNamesMemo.getOrInsertWith(property, func() []sema.Name { return computePossibleGetMethodNames(property) })
}

func computePossibleGetMethodNames(property sema.Name) []sema.Name {
	if property.IsSpecial() {
		return nil
	}
	id := property.String()
	if id == "" {
		return nil
	}
	first := []rune(id)[0]
	if !(unicode.IsLetter(first) || first == '_' || first == '$') || (first < 128 && isUpperASCII(byte(first))) {
		return nil
	}
	var result []sema.Name
	if StartsWithIsPrefix(id) {
		result = append(result, property)
	}
	c1, c2 := capitalizeASCII(id), capitalizeFirstWord(id)
	result = append(result, sema.NewName("get"+c1))
	if c2 != c1 {
		result = append(result, sema.NewName("get"+c2))
	}
	kept := result[:0]
	for _, n := range result {
		if p, ok := PropertyNameByGetMethodName(n); ok && p == property {
			kept = append(kept, n)
		}
	}
	return kept
}

// SetMethodName is setMethodName(getMethodName).
func SetMethodName(getter sema.Name) sema.Name {
	id := getter.String()
	rest, ok := strings.CutPrefix(id, "get")
	if !ok {
		rest, ok = strings.CutPrefix(id, "is")
	}
	if !ok {
		panic("memberscope: not a getter name: " + id)
	}
	return sema.NewName("set" + rest)
}

// PropertyNamesCandidatesByAccessorName is getPropertyNamesCandidatesByAccessorName.
func PropertyNamesCandidatesByAccessorName(name sema.Name) []sema.Name {
	return propertyNameCandidatesMemo.getOrInsertWith(name, func() []sema.Name {
		s := name.String()
		if strings.HasPrefix(s, "get") || strings.HasPrefix(s, "is") {
			if n, ok := PropertyNameByGetMethodName(name); ok {
				return []sema.Name{n}
			}
			return nil
		}
		if strings.HasPrefix(s, "set") {
			return PropertyNamesBySetMethodName(name)
		}
		return firjava.PropertyNameCandidatesBySpecialGetterName(name)
	})
}

// ----------------------------------------------------------------------------- symbols

type syntheticKey struct {
	session                    sema.SessionId
	name                       sema.Name
	getter, setter             sema.CallableSymbol
	modality                   sema.Modality
	hasModality                bool
	deprecatedOverrideOfHidden bool
}

var (
	syntheticProperties shardedMap[syntheticKey, sema.CallableSymbol]
	// deprecatedOverrideOfHidden are synthetic properties whose getter overrides a JDK member
	// hidden in its declaring class (FirSyntheticProperty.deprecatedOverrideOfHidden).
	deprecatedOverrideOfHidden shardedMap[sema.CallableSymbol, struct{}]
	// simpleSynthetic are the properties FirSyntheticPropertiesScope builds from a getter/setter
	// pair (FirSimpleSyntheticPropertySymbol), as opposed to FirJavaOverriddenSyntheticPropertySymbol.
	simpleSynthetic shardedMap[sema.CallableSymbol, struct{}]
)

// IsSimpleSyntheticProperty: symbol is FirSyntheticPropertySymbol && symbol !is
// FirJavaOverriddenSyntheticPropertySymbol.
func IsSimpleSyntheticProperty(s sema.CallableSymbol) bool {
	_, ok := simpleSynthetic.get(s)
	return ok
}

// IsDeprecatedOverrideOfHidden is FirSimpleSyntheticPropertySymbol.deprecatedOverrideOfHidden.
func IsDeprecatedOverrideOfHidden(p sema.CallableSymbol) bool {
	_, ok := deprecatedOverrideOfHidden.get(p)
	return ok
}

func buildSyntheticProperty(session sema.SessionId, id sema.CallableId, name sema.Name, getter, setter sema.CallableSymbol, modality *sema.Modality,
	deprecated bool) sema.CallableSymbol {
	key := syntheticKey{session: session, name: name, getter: getter, setter: setter, deprecatedOverrideOfHidden: deprecated}
	if modality != nil {
		key.modality, key.hasModality = *modality, true
	}
	if s, ok := syntheticProperties.get(key); ok {
		return s
	}
	g := getter.Data()
	gs, ok := g.Status.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: getter %v has no status", g.Id))
	}
	origin := sema.Origin{Kind: sema.OriginSynthetic, Session: session, Synthetic: sema.SynJavaSyntheticProperty}
	s := sema.AllocCallable(sema.CallableSyntheticProperty, id, origin, func(d *sema.CallableData) {
		d.DispatchClass = g.DispatchClass
		d.DispatchReceiverType = g.DispatchReceiverType
		d.Original = getter
		// FirSyntheticProperty.typeParameters are the getter's.
		d.TypeParameters = g.TypeParameters
		st := gs
		st.Flags &= sema.StatusReturnValueMustUse | sema.StatusReturnValueIgnorable
		if setter != 0 {
			st.Flags |= sema.StatusIsVar
		}
		if modality != nil {
			st.Modality = *modality
		}
		d.Status.Set(st)
		// FirSyntheticProperty.receiverParameter / contextParameters are the getter's: an
		// enhanced Java getter that overrides an extension property has them (getA(String $this)).
		shape := &sema.Signature{}
		if sig, ok := g.Signature.Get(); ok && sig != nil {
			shape.Receiver, shape.ContextParameters = sig.Receiver, sig.ContextParameters
		}
		d.Signature.Set(shape)
		// Unset while the getter's implicit type is not computed: the implicit return type of
		// the property is computed through the getter.
		if t, ok := g.ReturnType.Get(); ok {
			d.ReturnType.Set(t)
		}
		d.Annotations.Set(nil)
		d.Accessors.Set(sema.PropertyAccessors{Getter: getter, Setter: setter})
		d.Constant.Set(nil)
	})
	s = syntheticProperties.insertIfAbsent(key, s)
	if deprecated {
		deprecatedOverrideOfHidden.insertIfAbsent(s, struct{}{})
	}
	return s
}

// librarySyntheticSession: library classes' synthetic properties belong to no source session.
const librarySyntheticSession = sema.SessionId(math.MaxUint32)

func syntheticSessionOf(c sema.ClassSymbol) sema.SessionId {
	if o := c.Data().Origin; o.Kind == sema.OriginJavaSource {
		return o.Session
	}
	return librarySyntheticSession
}

// JavaOverriddenSyntheticProperty is the FirJavaOverriddenSyntheticPropertySymbol built by
// JavaClassUseSiteMemberScope for a Kotlin property implemented by Java accessors of class.
func JavaOverriddenSyntheticProperty(class sema.ClassSymbol, name sema.Name, getter, setter sema.CallableSymbol, modality *sema.Modality) sema.CallableSymbol {
	return buildSyntheticProperty(syntheticSessionOf(class), sema.MemberCallableId(class.ClassId(), name), name, getter, setter, modality, false)
}

// JavaOverriddenSyntheticPropertyWithAccessors is FirSignatureEnhancement.enhance of a
// FirJavaOverriddenSyntheticPropertySymbol: the same property over its enhanced accessors.
func JavaOverriddenSyntheticPropertyWithAccessors(property, getter, setter sema.CallableSymbol) sema.CallableSymbol {
	d := property.Data()
	if d.Origin.Kind != sema.OriginSynthetic {
		panic(fmt.Sprintf("memberscope: not a synthetic property: %v", d.Id))
	}
	st, ok := d.Status.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: synthetic property %v has no status", d.Id))
	}
	m := st.Modality
	return buildSyntheticProperty(d.Origin.Session, d.Id, d.Id.Name, getter, setter, &m, false)
}

// JavaAnnotationSyntheticProperty is the property of a Java annotation class method
// (JavaAnnotationSyntheticPropertiesScope): the method's status with final modality.
func JavaAnnotationSyntheticProperty(class sema.ClassSymbol, getter sema.CallableSymbol) sema.CallableSymbol {
	name := getter.Name()
	final := sema.Final
	return buildSyntheticProperty(syntheticSessionOf(class), sema.MemberCallableId(class.ClassId(), name), name, getter, 0, &final, false)
}

// SyntheticPropertyAccessors are the getter/setter of a synthetic property.
func SyntheticPropertyAccessors(p sema.CallableSymbol) (sema.PropertyAccessors, bool) {
	if p.Kind() != sema.CallableSyntheticProperty {
		return sema.PropertyAccessors{}, false
	}
	a, ok := p.Data().Accessors.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: synthetic property %v has no accessors", p.Data().Id))
	}
	return a, true
}
