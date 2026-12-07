package firjava

// Port of SignatureUtils.kt (computeJvmDescriptor), JvmBuiltInsSignatures.kt, the renamed
// built-ins of SpecialGenericSignatures.kt and BuiltinSpecialProperties.kt via
// crates/kestrel_resolve/src/java/jvm_signatures.rs. The signature tables are generated
// (jvmbuiltins_gen.go).

import (
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// InternalName is ClassId.internalName (JvmClassName.internalNameByClassId(mapKotlinToJava(...)
// ?: this)).
func InternalName(id sema.ClassId) string {
	if j, ok := JavaToKotlin().MapKotlinToJava(id.FqName()); ok {
		id = j
	}
	return internalName(id)
}

// JvmSignature is SignatureBuildingComponents.signature(classId, descriptor).
func JvmSignature(class sema.ClassId, descriptor string) string {
	return InternalName(class) + "." + descriptor
}

func primitiveSignature(short string) (string, bool) {
	switch short {
	case "Boolean":
		return "Z", true
	case "Byte":
		return "B", true
	case "Char":
		return "C", true
	case "Short":
		return "S", true
	case "Int":
		return "I", true
	case "Long":
		return "J", true
	case "Float":
		return "F", true
	case "Double":
		return "D", true
	case "BooleanArray":
		return "[Z", true
	case "ByteArray":
		return "[B", true
	case "CharArray":
		return "[C", true
	case "ShortArray":
		return "[S", true
	case "IntArray":
		return "[I", true
	case "LongArray":
		return "[J", true
	case "FloatArray":
		return "[F", true
	case "DoubleArray":
		return "[D", true
	}
	return "", false
}

var kotlinPackage = sema.ParseFqName("kotlin")

// JvmDescriptorRepresentation is ConeKotlinType.computeJvmDescriptorRepresentation()
// (appendConeType).
func JvmDescriptorRepresentation(env ts.Env, t sema.TypeId) string {
	var b strings.Builder
	appendConeType(env, t, &b, nil)
	return b.String()
}

func appendConeType(env ts.Env, t sema.TypeId, out *strings.Builder, visited []sema.TypeParamId) {
	d := t.Data()
	switch d.Kind {
	case sema.KClass:
		class := d.Class
		if class.Package() == kotlinPackage && !class.IsNested() {
			if s, ok := primitiveSignature(class.ShortName().String()); ok {
				out.WriteString(s)
				return
			}
		}
		id := class
		if j, ok := JavaToKotlin().MapKotlinToJava(class.FqName()); ok {
			id = j
		}
		if id == sema.StandardClassIDs().Array {
			out.WriteByte('[')
			for _, a := range d.Args() {
				if a.IsStar() {
					out.WriteByte('*')
				} else {
					appendConeType(env, a.Type, out, visited)
				}
			}
			return
		}
		out.WriteByte('L')
		out.WriteString(id.Package().SlashString())
		out.WriteByte('/')
		out.WriteString(id.Relative().String())
		out.WriteByte(';')
	case sema.KTypeParameter:
		if !contains(visited, d.Param) {
			visited = append(visited, d.Param)
			if bs := env.TypeParameterBounds(d.Param); len(bs) > 0 {
				appendConeType(env, bs[0], out, visited)
				return
			}
		}
		out.WriteString("Ljava/lang/Object;")
	case sema.KDefinitelyNotNull:
		appendConeType(env, d.Original(), out, visited)
	case sema.KFlexible:
		appendConeType(env, d.Lower, out, visited)
	}
}

// ComputeJvmDescriptor is FirFunction.computeJvmDescriptor().
func ComputeJvmDescriptor(env ts.Env, f sema.CallableSymbol) string {
	d := f.Data()
	var b strings.Builder
	if d.Kind == sema.CallableConstructor {
		b.WriteString("<init>")
	} else {
		b.WriteString(d.Id.Name.String())
	}
	b.WriteByte('(')
	if sig, ok := d.Signature.Get(); ok && sig != nil {
		for _, p := range sig.ValueParameters {
			appendConeType(env, p.Type, &b, nil)
		}
	}
	b.WriteByte(')')
	rt, ok := d.ReturnType.Get()
	isVoid := !ok || (rt.Kind() == sema.KClass && rt.ClassId() == sema.StandardClassIDs().Unit)
	if d.Kind != sema.CallableFunction || isVoid {
		b.WriteByte('V')
	} else {
		appendConeType(env, rt, &b, nil)
	}
	return b.String()
}

// ComputeJvmSignature is FirFunction.computeJvmSignature() for a member of class.
func ComputeJvmSignature(env ts.Env, class sema.ClassId, f sema.CallableSymbol) string {
	return JvmSignature(class, ComputeJvmDescriptor(env, f))
}

// JvmDescriptorWithoutReturn is computeJvmDescriptor(includeReturnType = false) with a custom
// name and parameter types.
func JvmDescriptorWithoutReturn(env ts.Env, name string, parameters []sema.TypeId) string {
	var b strings.Builder
	b.WriteString(name)
	b.WriteByte('(')
	for _, p := range parameters {
		appendConeType(env, p, &b, nil)
	}
	b.WriteByte(')')
	return b.String()
}

// JvmBuiltInsSignatures is JvmBuiltInsSignatures.
type JvmBuiltInsSignaturesData struct {
	DropListMethodSignatures map[string]bool
	HiddenMethodSignatures   map[string]bool
	DeprecatedListMethods    map[string]bool
	VisibleMethodSignatures  map[string]bool
	// VisibleMethodSignaturesList is VISIBLE_METHOD_SIGNATURES in declaration order (for
	// myCallableNames of final classes).
	VisibleMethodSignaturesList  []string
	MutableMethodSignatures      map[string]bool
	HiddenConstructorSignatures  map[string]bool
	VisibleConstructorSignatures map[string]bool
}

func setOf(xs []string) map[string]bool {
	m := make(map[string]bool, len(xs))
	for _, x := range xs {
		m[x] = true
	}
	return m
}

// JvmBuiltInsSignatures is the process-wide JvmBuiltInsSignatures object.
var JvmBuiltInsSignatures = sync.OnceValue(func() *JvmBuiltInsSignaturesData {
	s := &JvmBuiltInsSignaturesData{
		DropListMethodSignatures: setOf(dropListMethodSignatures), HiddenMethodSignatures: setOf(hiddenMethodSignatures),
		DeprecatedListMethods: setOf(deprecatedListMethods), VisibleMethodSignatures: setOf(visibleMethodSignaturesList),
		VisibleMethodSignaturesList: visibleMethodSignaturesList, MutableMethodSignatures: setOf(mutableMethodSignatures),
		HiddenConstructorSignatures: map[string]bool{}, VisibleConstructorSignatures: map[string]bool{},
	}
	for _, w := range []string{"Boolean", "Byte", "Double", "Float", "Byte", "Integer", "Long", "Short"} {
		s.HiddenConstructorSignatures["java/lang/"+w+".<init>(Ljava/lang/String;)V"] = true
	}
	s.HiddenConstructorSignatures["java/lang/Float.<init>(D)V"] = true
	for _, p := range hiddenStringConstructorParameters {
		s.HiddenConstructorSignatures["java/lang/String.<init>("+p+")V"] = true
	}
	s.VisibleConstructorSignatures["java/lang/Throwable.<init>(Ljava/lang/String;Ljava/lang/Throwable;ZZ)V"] = true
	return s
})

const atomicPkg = "java/util/concurrent/atomic/"

// jvmSignaturesForRenamedBuiltIns is SpecialGenericSignatures.JVM_SIGNATURES_FOR_RENAMED_BUILT_INS.
var jvmSignaturesForRenamedBuiltIns = sync.OnceValue(func() map[string]bool {
	m := map[string]bool{}
	for _, e := range [][4]string{
		{"java/lang/Number", "byteValue", "", "B"}, {"java/lang/Number", "shortValue", "", "S"}, {"java/lang/Number", "intValue", "", "I"},
		{"java/lang/Number", "longValue", "", "J"}, {"java/lang/Number", "floatValue", "", "F"}, {"java/lang/Number", "doubleValue", "", "D"},
		{"java/util/List", "remove", "I", "Ljava/lang/Object;"}, {"java/lang/CharSequence", "charAt", "I", "C"},
	} {
		m[e[0]+"."+e[1]+"("+e[2]+")"+e[3]] = true
	}
	o := "Ljava/lang/Object;"
	for _, e := range [][4]string{
		{"AtomicInteger", "get", "", "I"}, {"AtomicInteger", "set", "I", "V"}, {"AtomicInteger", "getAndSet", "I", "I"},
		{"AtomicInteger", "getAndAdd", "I", "I"}, {"AtomicInteger", "addAndGet", "I", "I"},
		{"AtomicLong", "get", "", "J"}, {"AtomicLong", "set", "J", "V"}, {"AtomicLong", "getAndSet", "J", "J"},
		{"AtomicLong", "getAndAdd", "J", "J"}, {"AtomicLong", "addAndGet", "J", "J"},
		{"AtomicBoolean", "get", "", "Z"}, {"AtomicBoolean", "set", "Z", "V"}, {"AtomicBoolean", "getAndSet", "Z", "Z"},
		{"AtomicReference", "get", "", o}, {"AtomicReference", "set", o, "V"}, {"AtomicReference", "getAndSet", o, o},
		{"AtomicIntegerArray", "get", "I", "I"}, {"AtomicIntegerArray", "set", "II", "V"}, {"AtomicIntegerArray", "getAndSet", "II", "I"},
		{"AtomicIntegerArray", "compareAndSet", "III", "Z"}, {"AtomicIntegerArray", "getAndAdd", "II", "I"}, {"AtomicIntegerArray", "addAndGet", "II", "I"},
		{"AtomicLongArray", "get", "I", "J"}, {"AtomicLongArray", "set", "IJ", "V"}, {"AtomicLongArray", "getAndSet", "IJ", "J"},
		{"AtomicLongArray", "compareAndSet", "IJJ", "Z"}, {"AtomicLongArray", "getAndAdd", "IJ", "J"}, {"AtomicLongArray", "addAndGet", "IJ", "J"},
		{"AtomicReferenceArray", "get", "I", o}, {"AtomicReferenceArray", "set", "I" + o, "V"}, {"AtomicReferenceArray", "getAndSet", "I" + o, o},
		{"AtomicReferenceArray", "compareAndSet", "I" + o + o, "Z"},
	} {
		m[atomicPkg+e[0]+"."+e[1]+"("+e[2]+")"+e[3]] = true
	}
	return m
})

// IsJvmSignatureForRenamedBuiltIn: signature is in JVM_SIGNATURES_FOR_RENAMED_BUILT_INS.
func IsJvmSignatureForRenamedBuiltIn(signature string) bool {
	return jvmSignaturesForRenamedBuiltIns()[signature]
}

// builtinSpecialGetterFqNames is BuiltinSpecialProperties.GETTER_FQ_NAMES.
var builtinSpecialGetterFqNames = sync.OnceValue(func() map[sema.FqName]bool {
	m := map[sema.FqName]bool{}
	for _, s := range []string{"java.lang.Enum.name", "java.lang.Enum.ordinal", "java.util.Collection.size", "java.util.Map.size",
		"java.lang.CharSequence.length", "java.util.Map.keySet", "java.util.Map.values", "java.util.Map.entrySet",
		"java.util.concurrent.atomic.AtomicIntegerArray.length", "java.util.concurrent.atomic.AtomicLongArray.length",
		"java.util.concurrent.atomic.AtomicReferenceArray.length"} {
		m[sema.ParseFqName(s)] = true
	}
	return m
})

// IsBuiltinSpecialGetterFqName: fq is in BuiltinSpecialProperties.GETTER_FQ_NAMES.
func IsBuiltinSpecialGetterFqName(fq sema.FqName) bool { return builtinSpecialGetterFqNames()[fq] }

// PropertyNameCandidatesBySpecialGetterName is
// BuiltinSpecialProperties.getPropertyNameCandidatesBySpecialGetterName.
func PropertyNameCandidatesBySpecialGetterName(name sema.Name) []sema.Name {
	var ns []string
	switch name.String() {
	case "name":
		ns = []string{"name"}
	case "ordinal":
		ns = []string{"ordinal"}
	case "size":
		ns = []string{"size"}
	case "length":
		ns = []string{"length", "size"}
	case "keySet":
		ns = []string{"keys"}
	case "values":
		ns = []string{"values"}
	case "entrySet":
		ns = []string{"entries"}
	}
	out := make([]sema.Name, len(ns))
	for i, n := range ns {
		out[i] = sema.NewName(n)
	}
	return out
}

type renamedBuiltIn struct {
	signature, name, jvm string
}

// renamedBuiltIns is SpecialGenericSignatures.NAME_AND_SIGNATURE_TO_JVM_REPRESENTATION_NAME_MAP
// as (built-in signature, built-in name, JVM name), in declaration order.
var renamedBuiltIns = sync.OnceValue(func() []renamedBuiltIn {
	o := "Ljava/lang/Object;"
	var v []renamedBuiltIn
	add := func(class, name, params, ret, jvm string) {
		v = append(v, renamedBuiltIn{class + "." + name + "(" + params + ")" + ret, name, jvm})
	}
	for _, e := range [][3]string{{"toByte", "B", "byteValue"}, {"toShort", "S", "shortValue"}, {"toInt", "I", "intValue"},
		{"toLong", "J", "longValue"}, {"toFloat", "F", "floatValue"}, {"toDouble", "D", "doubleValue"}} {
		add("java/lang/Number", e[0], "", e[1], e[2])
	}
	add("java/util/List", "removeAt", "I", o, "remove")
	add("java/lang/CharSequence", "get", "I", "C", "charAt")
	for _, e := range [][2]string{{"AtomicInteger", "I"}, {"AtomicLong", "J"}} {
		c, t := atomicPkg+e[0], e[1]
		add(c, "load", "", t, "get")
		add(c, "store", t, "V", "set")
		add(c, "exchange", t, t, "getAndSet")
		add(c, "fetchAndAdd", t, t, "getAndAdd")
		add(c, "addAndFetch", t, t, "addAndGet")
	}
	add(atomicPkg+"AtomicBoolean", "load", "", "Z", "get")
	add(atomicPkg+"AtomicBoolean", "store", "Z", "V", "set")
	add(atomicPkg+"AtomicBoolean", "exchange", "Z", "Z", "getAndSet")
	add(atomicPkg+"AtomicReference", "load", "", o, "get")
	add(atomicPkg+"AtomicReference", "store", o, "V", "set")
	add(atomicPkg+"AtomicReference", "exchange", o, o, "getAndSet")
	for _, e := range [][2]string{{"AtomicIntegerArray", "I"}, {"AtomicLongArray", "J"}} {
		c, t := atomicPkg+e[0], e[1]
		add(c, "loadAt", "I", t, "get")
		add(c, "storeAt", "I"+t, "V", "set")
		add(c, "exchangeAt", "I"+t, t, "getAndSet")
		add(c, "compareAndSetAt", "I"+t+t, "Z", "compareAndSet")
		add(c, "fetchAndAddAt", "I"+t, t, "getAndAdd")
		add(c, "addAndFetchAt", "I"+t, t, "addAndGet")
	}
	c := atomicPkg + "AtomicReferenceArray"
	add(c, "loadAt", "I", o, "get")
	add(c, "storeAt", "I"+o, "V", "set")
	add(c, "exchangeAt", "I"+o, o, "getAndSet")
	add(c, "compareAndSetAt", "I"+o+o, "Z", "compareAndSet")
	return v
})

// JvmNameOfRenamedBuiltIn is SIGNATURE_TO_JVM_REPRESENTATION_NAME[signature].
func JvmNameOfRenamedBuiltIn(signature string) (string, bool) {
	for _, r := range renamedBuiltIns() {
		if r.signature == signature {
			return r.jvm, true
		}
	}
	return "", false
}

// IsSameAsRenamedInJvmBuiltin is ORIGINAL_SHORT_NAMES (sameAsRenamedInJvmBuiltin).
func IsSameAsRenamedInJvmBuiltin(name sema.Name) bool {
	s := name.String()
	for _, r := range renamedBuiltIns() {
		if r.name == s {
			return true
		}
	}
	return false
}

// BuiltinFunctionNameByJvmName is getBuiltinFunctionNamesByJvmName
// (JVM_SHORT_NAME_TO_BUILTIN_SHORT_NAMES_MAP, last wins).
func BuiltinFunctionNameByJvmName(name sema.Name) (sema.Name, bool) {
	s := name.String()
	rs := renamedBuiltIns()
	for i := len(rs) - 1; i >= 0; i-- {
		if rs[i].jvm == s {
			return sema.NewName(rs[i].name), true
		}
	}
	return 0, false
}

// ErasedCollectionParameterNames is ERASED_COLLECTION_PARAMETER_NAMES.
var ErasedCollectionParameterNames = [3]string{"containsAll", "removeAll", "retainAll"}

type erasedValueParameter struct{ name, signature string }

// erasedValueParameters is ERASED_VALUE_PARAMETERS_SIGNATURES and their short names.
var erasedValueParameters = sync.OnceValue(func() []erasedValueParameter {
	o := "Ljava/lang/Object;"
	v := []erasedValueParameter{
		{"contains", "java/util/Collection.contains(" + o + ")Z"}, {"remove", "java/util/Collection.remove(" + o + ")Z"},
		{"containsKey", "java/util/Map.containsKey(" + o + ")Z"}, {"containsValue", "java/util/Map.containsValue(" + o + ")Z"},
		{"remove", "java/util/Map.remove(" + o + o + ")Z"}, {"getOrDefault", "java/util/Map.getOrDefault(" + o + o + ")" + o},
		{"get", "java/util/Map.get(" + o + ")" + o}, {"remove", "java/util/Map.remove(" + o + ")" + o},
		{"indexOf", "java/util/List.indexOf(" + o + ")I"}, {"lastIndexOf", "java/util/List.lastIndexOf(" + o + ")I"},
	}
	for _, n := range ErasedCollectionParameterNames {
		v = append(v, erasedValueParameter{n, "java/util/Collection." + n + "(Ljava/util/Collection;)Z"})
	}
	return v
})

// IsSameAsBuiltinMethodWithErasedValueParameters is sameAsBuiltinMethodWithErasedValueParameters.
func IsSameAsBuiltinMethodWithErasedValueParameters(name sema.Name) bool {
	s := name.String()
	for _, e := range erasedValueParameters() {
		if e.name == s {
			return true
		}
	}
	return false
}

// HasErasedValueParametersInJava: signature is in ERASED_VALUE_PARAMETERS_SIGNATURES.
func HasErasedValueParametersInJava(signature string) bool {
	for _, e := range erasedValueParameters() {
		if e.signature == signature {
			return true
		}
	}
	return false
}

// IsBuiltinSpecialPropertyShortName is BuiltinSpecialProperties.SPECIAL_SHORT_NAMES.
func IsBuiltinSpecialPropertyShortName(name sema.Name) bool {
	switch name.String() {
	case "name", "ordinal", "size", "length", "keys", "values", "entries":
		return true
	}
	return false
}
