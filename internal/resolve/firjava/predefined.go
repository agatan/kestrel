package firjava

// Port of predefinedEnhancementInfo.kt (and SignatureBuildingComponents) via
// crates/kestrel_resolve/src/java/enhancement/predefined.rs.

import (
	"strings"
	"sync"

	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// PredefinedFunctionEnhancementInfo is PredefinedFunctionEnhancementInfo.
type PredefinedFunctionEnhancementInfo struct {
	// ReturnTypeInfo and ParametersInfo entries are nil without info.
	ReturnTypeInfo TypeEnhancementInfo
	ParametersInfo []TypeEnhancementInfo
	// ErrorsSince (valid when HasErrorsSince): before it, the qualifiers are warnings.
	ErrorsSince    ts.LanguageVersion
	HasErrorsSince bool
	// MustUseReturnValue: returnValueStatus == MustUse.
	MustUseReturnValue bool
}

// forLanguageVersion is useWarningsIfErrorModeIsNotEnabledYet (warningModeClone before the
// version, which also drops the return value status).
func (p *PredefinedFunctionEnhancementInfo) forLanguageVersion(v ts.LanguageVersion) PredefinedFunctionEnhancementInfo {
	if !p.HasErrorsSince || p.ErrorsSince.AtMost(v) {
		return *p
	}
	w := PredefinedFunctionEnhancementInfo{}
	if p.ReturnTypeInfo != nil {
		w.ReturnTypeInfo = p.ReturnTypeInfo.copyForWarnings()
	}
	for _, i := range p.ParametersInfo {
		if i != nil {
			i = i.copyForWarnings()
		}
		w.ParametersInfo = append(w.ParametersInfo, i)
	}
	return w
}

var (
	qNullable    = TypeQualifiers{Nullability: Nullable}
	qNotPlatform = TypeQualifiers{Nullability: NotNull}
	qNotNullable = TypeQualifiers{Nullability: NotNull, DefinitelyNotNull: true}
)

type predefParam struct {
	desc string
	q    []TypeQualifiers
}

type predefFunction struct {
	class, name string
	since       [2]uint8 // 0: errors in every version
	params      []predefParam
	returns     *predefParam // nil: V without info
	mustUse     bool
}

const (
	jlObject        = "java/lang/Object"
	jfPredicate     = "java/util/function/Predicate"
	jfFunction      = "java/util/function/Function"
	jfConsumer      = "java/util/function/Consumer"
	jfBiFunction    = "java/util/function/BiFunction"
	jfBiConsumer    = "java/util/function/BiConsumer"
	jfUnaryOperator = "java/util/function/UnaryOperator"
	juStream        = "java/util/stream/Stream"
	juOptional      = "java/util/Optional"
)

func escapeClassName(internal string) string {
	if len(internal) > 1 {
		return "L" + internal + ";"
	}
	return internal
}

func predefTable() []predefFunction {
	p := func(d string, q ...TypeQualifiers) predefParam { return predefParam{d, q} }
	r := func(d string, q ...TypeQualifiers) *predefParam { x := p(d, q...); return &x }
	np, nb, nn := qNotPlatform, qNullable, qNotNullable
	listLike := func(class string, major, minor uint8) []predefFunction {
		v := [2]uint8{major, minor}
		return []predefFunction{
			{class: class, name: "addFirst", since: v, params: []predefParam{p(jlObject, np)}},
			{class: class, name: "addLast", since: v, params: []predefParam{p(jlObject, np)}},
			{class: class, name: "removeFirst", since: v, returns: r(jlObject, np)},
			{class: class, name: "removeLast", since: v, returns: r(jlObject, np)},
		}
	}
	t := []predefFunction{
		{class: "java/util/Iterator", name: "forEachRemaining", params: []predefParam{p(jfConsumer, np, np)}},
		{class: "java/lang/Iterable", name: "spliterator", returns: r("java/util/Spliterator", np, np), mustUse: true},
		{class: "java/util/Collection", name: "removeIf", params: []predefParam{p(jfPredicate, np, np)}, returns: r("Z")},
		{class: "java/util/Collection", name: "stream", returns: r(juStream, np, np), mustUse: true},
		{class: "java/util/Collection", name: "parallelStream", returns: r(juStream, np, np), mustUse: true},
		{class: "java/util/List", name: "replaceAll", params: []predefParam{p(jfUnaryOperator, np, np)}},
	}
	t = append(t, listLike("java/util/List", 2, 1)...)
	t = append(t, listLike("java/util/LinkedList", 2, 1)...)
	t = append(t, listLike("java/util/LinkedHashSet", 2, 2)...)
	t = append(t, []predefFunction{
		{class: "java/util/LinkedHashSet", name: "getFirst", since: [2]uint8{2, 2}, returns: r(jlObject, np), mustUse: true},
		{class: "java/util/LinkedHashSet", name: "getLast", since: [2]uint8{2, 2}, returns: r(jlObject, np), mustUse: true},
		{class: "java/util/Map", name: "forEach", params: []predefParam{p(jfBiConsumer, np, np, np)}},
		{class: "java/util/Map", name: "putIfAbsent", params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r(jlObject, nb)},
		{class: "java/util/Map", name: "replace", params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r(jlObject, nb)},
		{class: "java/util/Map", name: "replace", params: []predefParam{p(jlObject, np), p(jlObject, np), p(jlObject, np)}, returns: r("Z")},
		{class: "java/util/Map", name: "replaceAll", params: []predefParam{p(jfBiFunction, np, np, np, np)}},
		{class: "java/util/Map", name: "compute", params: []predefParam{p(jlObject, np), p(jfBiFunction, np, np, nb, nb)}, returns: r(jlObject, nb)},
		{class: "java/util/Map", name: "computeIfAbsent", params: []predefParam{p(jlObject, np), p(jfFunction, np, np, np)}, returns: r(jlObject, np)},
		{class: "java/util/Map", name: "computeIfPresent", params: []predefParam{p(jlObject, np), p(jfBiFunction, np, np, nn, nb)}, returns: r(jlObject, nb)},
		{class: "java/util/Map", name: "merge", params: []predefParam{p(jlObject, np), p(jlObject, nn), p(jfBiFunction, np, nn, nn, nb)}, returns: r(jlObject, nb)},
		{class: "java/util/LinkedHashMap", name: "putFirst", since: [2]uint8{2, 2}, params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r(jlObject, nb)},
		{class: "java/util/LinkedHashMap", name: "putLast", since: [2]uint8{2, 2}, params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r(jlObject, nb)},
		{class: juOptional, name: "empty", returns: r(juOptional, np, nn), mustUse: true},
		{class: juOptional, name: "of", params: []predefParam{p(jlObject, nn)}, returns: r(juOptional, np, nn), mustUse: true},
		{class: juOptional, name: "ofNullable", params: []predefParam{p(jlObject, nb)}, returns: r(juOptional, np, nn), mustUse: true},
		{class: juOptional, name: "get", returns: r(jlObject, nn), mustUse: true},
		{class: juOptional, name: "ifPresent", params: []predefParam{p(jfConsumer, np, nn)}},
		{class: "java/lang/ref/Reference", name: "get", returns: r(jlObject, nb)},
		{class: jfPredicate, name: "test", params: []predefParam{p(jlObject, np)}, returns: r("Z")},
		{class: "java/util/function/BiPredicate", name: "test", params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r("Z")},
		{class: jfConsumer, name: "accept", params: []predefParam{p(jlObject, np)}},
		{class: jfBiConsumer, name: "accept", params: []predefParam{p(jlObject, np), p(jlObject, np)}},
		{class: jfFunction, name: "apply", params: []predefParam{p(jlObject, np)}, returns: r(jlObject, np)},
		{class: jfBiFunction, name: "apply", params: []predefParam{p(jlObject, np), p(jlObject, np)}, returns: r(jlObject, np)},
		{class: "java/util/function/Supplier", name: "get", returns: r(jlObject, np)},
	}...)
	return t
}

func enhancementInfo(q []TypeQualifiers) TypeEnhancementInfo {
	if len(q) == 0 {
		return nil
	}
	m := make(TypeEnhancementInfo, len(q))
	for i, x := range q {
		m[i] = x
	}
	return m
}

// predefinedFunctionEnhancementInfoBySignature is PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE,
// keyed by <internal class name>.<name>(<parameter descriptors>)<return descriptor>.
var predefinedFunctionEnhancementInfoBySignature = sync.OnceValue(func() map[string]*PredefinedFunctionEnhancementInfo {
	m := map[string]*PredefinedFunctionEnhancementInfo{}
	for _, e := range predefTable() {
		var params strings.Builder
		info := &PredefinedFunctionEnhancementInfo{MustUseReturnValue: e.mustUse}
		for _, p := range e.params {
			params.WriteString(escapeClassName(p.desc))
			info.ParametersInfo = append(info.ParametersInfo, enhancementInfo(p.q))
		}
		ret := "V"
		if e.returns != nil {
			ret = escapeClassName(e.returns.desc)
			info.ReturnTypeInfo = enhancementInfo(e.returns.q)
		}
		if e.since != [2]uint8{} {
			info.ErrorsSince, info.HasErrorsSince = ts.LanguageVersion{Major: e.since[0], Minor: e.since[1]}, true
		}
		m[e.class+"."+e.name+"("+params.String()+")"+ret] = info
	}
	return m
})
