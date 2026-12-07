package library

// The JVM naming helpers of binary library loading (via
// crates/kestrel_resolve/src/library/jvm_names.rs): FileBasedKotlinClass.resolveNameByInternalName
// and resolveKotlinNameByType (FileBasedKotlinClass.java), JavaToKotlinClassMap (the class
// literal mapping and the Kotlin -> Java direction JvmBuiltInsSignatures.isSerializableInJava
// uses), ClassMapperLite and SpecialJvmAnnotations.

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/sema"
)

type innerClassEntry struct {
	outer, name       string
	hasOuter, hasName bool
}

// innerClassesInfo is FileBasedKotlinClass.InnerClassesInfo: inner class internal name ->
// (outer, simple name).
type innerClassesInfo map[string]innerClassEntry

func newInnerClassesInfo(ics []classfile.InnerClass) innerClassesInfo {
	m := make(innerClassesInfo, len(ics))
	for _, ic := range ics {
		// map.put: a later entry for the same name replaces the earlier one.
		m[ic.InnerClass] = innerClassEntry{ic.OuterClass.V, ic.InnerName.V, ic.OuterClass.Set, ic.InnerName.Set}
	}
	return m
}

// resolveNameByInternalName is resolveNameByInternalName.
func (info innerClassesInfo) resolveNameByInternalName(name string) sema.ClassId {
	if !strings.Contains(name, "$") {
		return topLevelFromInternal(name)
	}
	var classes []string
	local := false
	// A malformed InnerClasses attribute can chain outer classes in a cycle; every entry is
	// visited at most once (upstream loops without end).
	for steps := 0; steps <= len(info); steps++ {
		e, ok := info[name]
		if !ok {
			break
		}
		if !e.hasOuter {
			local = true
			break
		}
		// innerSimpleName is null for anonymous classes, which always have a null outer name
		// and stop the loop above; javac never emits an outer without a name.
		classes = append(classes, e.name)
		name = e.outer
	}
	outermost := sema.ParseFqName(strings.ReplaceAll(name, "/", "."))
	classes = append(classes, outermost.ShortName().String())
	slices.Reverse(classes)
	relative := sema.FqRoot
	for _, s := range classes {
		relative = relative.Child(sema.NewName(s))
	}
	pkg, _ := outermost.Parent()
	return sema.NewClassId(pkg, relative, local)
}

// resolveNameByDesc is resolveNameByDesc: Lpkg/A$B; -> class id.
func (info innerClassesInfo) resolveNameByDesc(desc string) (sema.ClassId, bool) {
	name, ok := strings.CutPrefix(desc, "L")
	if !ok {
		return 0, false
	}
	if name, ok = strings.CutSuffix(name, ";"); !ok {
		return 0, false
	}
	return info.resolveNameByInternalName(name), true
}

// resolveKotlinNameByType is resolveKotlinNameByType: a class literal's class id
// (ClassLiteralValue.classId; the array nesting is not kept by FIR's AnnotationsLoader). ok
// false for descriptors that are neither primitive nor object types (V).
func (info innerClassesInfo) resolveKotlinNameByType(desc string) (sema.ClassId, bool) {
	dimensions := 0
	for dimensions < len(desc) && desc[dimensions] == '[' {
		dimensions++
	}
	element := desc[dimensions:]
	if primitive, ok := primitiveByDesc(element); ok {
		if dimensions > 0 {
			primitive += "Array"
		}
		return kotlinClass(primitive), true
	}
	java, ok := info.resolveNameByDesc(element)
	if !ok {
		return 0, false
	}
	if k, ok := mapJavaToKotlin(java.FqName()); ok {
		return k, true
	}
	return java, true
}

func topLevelFromInternal(name string) sema.ClassId {
	fq := sema.ParseFqName(strings.ReplaceAll(name, "/", "."))
	pkg, _ := fq.Parent()
	return sema.TopLevelClassId(pkg, fq.ShortName())
}

// primitiveByDesc is JvmPrimitiveType.getByDesc(desc)?.primitiveType.typeName.
func primitiveByDesc(desc string) (string, bool) {
	switch desc {
	case "Z":
		return "Boolean", true
	case "C":
		return "Char", true
	case "B":
		return "Byte", true
	case "S":
		return "Short", true
	case "I":
		return "Int", true
	case "F":
		return "Float", true
	case "J":
		return "Long", true
	case "D":
		return "Double", true
	}
	return "", false
}

const bigArity = 23

type classMaps struct {
	javaToKotlin map[sema.FqName]sema.ClassId
	kotlinToJava map[sema.FqName]sema.ClassId
}

var theClassMaps = sync.OnceValue(func() *classMaps {
	m := &classMaps{javaToKotlin: map[sema.FqName]sema.ClassId{}, kotlinToJava: map[sema.FqName]sema.ClassId{}}
	cid := sema.ParseClassId
	add := func(java, kotlin sema.ClassId) {
		m.javaToKotlin[java.FqName()] = kotlin
		m.kotlinToJava[kotlin.FqName()] = java
	}
	for _, p := range [][2]string{
		{"java/lang/Object", "kotlin/Any"}, {"java/lang/String", "kotlin/String"}, {"java/lang/CharSequence", "kotlin/CharSequence"},
		{"java/lang/Throwable", "kotlin/Throwable"}, {"java/lang/Cloneable", "kotlin/Cloneable"}, {"java/lang/Number", "kotlin/Number"},
		{"java/lang/Comparable", "kotlin/Comparable"}, {"java/lang/Enum", "kotlin/Enum"}, {"java/lang/annotation/Annotation", "kotlin/Annotation"},
	} {
		add(cid(p[0]), cid(p[1]))
	}
	// mutabilityMappings: java class <-> read-only Kotlin class; mutable Kotlin class -> java.
	for _, p := range [][3]string{
		{"java/lang/Iterable", "kotlin/collections/Iterable", "kotlin/collections/MutableIterable"},
		{"java/util/Iterator", "kotlin/collections/Iterator", "kotlin/collections/MutableIterator"},
		{"java/util/Collection", "kotlin/collections/Collection", "kotlin/collections/MutableCollection"},
		{"java/util/List", "kotlin/collections/List", "kotlin/collections/MutableList"},
		{"java/util/Set", "kotlin/collections/Set", "kotlin/collections/MutableSet"},
		{"java/util/ListIterator", "kotlin/collections/ListIterator", "kotlin/collections/MutableListIterator"},
		{"java/util/Map", "kotlin/collections/Map", "kotlin/collections/MutableMap"},
		{"java/util/Map.Entry", "kotlin/collections/Map.Entry", "kotlin/collections/MutableMap.MutableEntry"},
	} {
		add(cid(p[0]), cid(p[1]))
		m.kotlinToJava[cid(p[2]).FqName()] = cid(p[0])
	}
	for _, p := range [][2]string{{"Boolean", "Boolean"}, {"Character", "Char"}, {"Byte", "Byte"}, {"Short", "Short"},
		{"Integer", "Int"}, {"Float", "Float"}, {"Long", "Long"}, {"Double", "Double"}} {
		add(cid("java/lang/"+p[0]), cid("kotlin/"+p[1]))
	}
	// CompanionObjectMapping: number types, String, Boolean, Enum.
	for _, n := range []string{"Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Boolean", "Enum"} {
		add(cid("kotlin/jvm/internal/"+n+"CompanionObject"), cid("kotlin/"+n+".Companion"))
	}
	kFunction := cid("kotlin/reflect/KFunction")
	for i := range bigArity {
		add(cid(fmt.Sprintf("kotlin/jvm/functions/Function%d", i)), cid(fmt.Sprintf("kotlin/Function%d", i)))
		m.kotlinToJava[sema.ParseFqName(fmt.Sprintf("kotlin.reflect.KFunction%d", i))] = kFunction
	}
	for i := range bigArity - 1 {
		m.kotlinToJava[sema.ParseFqName(fmt.Sprintf("kotlin.reflect.KSuspendFunction%d", i))] = kFunction
	}
	for _, p := range [][2]string{{"AtomicInt", "AtomicInteger"}, {"AtomicLong", "AtomicLong"}, {"AtomicBoolean", "AtomicBoolean"},
		{"AtomicReference", "AtomicReference"}, {"AtomicIntArray", "AtomicIntegerArray"}, {"AtomicLongArray", "AtomicLongArray"},
		{"AtomicArray", "AtomicReferenceArray"}} {
		m.kotlinToJava[sema.ParseFqName("kotlin.concurrent.atomics."+p[0])] = cid("java/util/concurrent/atomic/" + p[1])
	}
	m.kotlinToJava[sema.ParseFqName("kotlin.Nothing")] = cid("java/lang/Void")
	return m
})

// mapJavaToKotlin is JavaToKotlinClassMap.mapJavaToKotlin.
func mapJavaToKotlin(fq sema.FqName) (sema.ClassId, bool) {
	c, ok := theClassMaps().javaToKotlin[fq]
	return c, ok
}

// serializableJavaClasses are the Java classes (mapped from Kotlin by mapKotlinToJava) that
// implement java.io.Serializable in the JDK. Upstream asks its own JVM by reflection
// (Class.forName(..).isAssignableFrom); the answer is fixed for the JDK classes that occur.
var serializableJavaClasses = sync.OnceValue(func() map[sema.ClassId]bool {
	m := map[sema.ClassId]bool{}
	for _, s := range []string{"java/lang/String", "java/lang/Throwable", "java/lang/Number", "java/lang/Enum", "java/lang/Boolean",
		"java/lang/Character", "java/lang/Byte", "java/lang/Short", "java/lang/Integer", "java/lang/Float", "java/lang/Long",
		"java/lang/Double", "java/util/concurrent/atomic/AtomicInteger", "java/util/concurrent/atomic/AtomicLong",
		"java/util/concurrent/atomic/AtomicBoolean", "java/util/concurrent/atomic/AtomicReference",
		"java/util/concurrent/atomic/AtomicIntegerArray", "java/util/concurrent/atomic/AtomicLongArray",
		"java/util/concurrent/atomic/AtomicReferenceArray"} {
		m[sema.ParseClassId(s)] = true
	}
	return m
})

var primitiveArrays = map[string]bool{"BooleanArray": true, "CharArray": true, "ByteArray": true, "ShortArray": true,
	"IntArray": true, "FloatArray": true, "LongArray": true, "DoubleArray": true}

// isSerializableInJava is JvmBuiltInsSignatures.isSerializableInJava.
func isSerializableInJava(id sema.ClassId) bool {
	if isArrayOrPrimitiveArray(id) {
		return true
	}
	fq := id.FqName()
	if isKotlinFunctionWithBigArity(fq.String()) {
		return false // kotlin.jvm.functions.FunctionN / kotlin.reflect.KFunction are interfaces
	}
	java, ok := theClassMaps().kotlinToJava[fq]
	return ok && serializableJavaClasses()[java]
}

func isKotlinFunctionWithBigArity(s string) bool {
	for _, p := range []struct {
		prefix string
		cutoff int
	}{{"kotlin.Function", bigArity}, {"kotlin.coroutines.SuspendFunction", bigArity - 1},
		{"kotlin.reflect.KFunction", bigArity}, {"kotlin.reflect.KSuspendFunction", bigArity - 1}} {
		arity, ok := strings.CutPrefix(s, p.prefix)
		if !ok || strings.HasPrefix(arity, "0") || arity == "" || strings.ContainsAny(arity, "+-") {
			continue
		}
		if a, err := strconv.ParseUint(arity, 10, 64); err == nil && a >= uint64(p.cutoff) {
			return true
		}
	}
	return false
}

// isArrayOrPrimitiveArray is JvmBuiltInsSignatures.isArrayOrPrimitiveArray.
func isArrayOrPrimitiveArray(id sema.ClassId) bool {
	if id.Package() != sema.FqRoot.Child(sema.KnownKotlin) || id.IsNested() {
		return false
	}
	n := id.ShortName().String()
	return n == "Array" || primitiveArrays[n]
}

var classMapperLite = sync.OnceValue(func() map[string]string {
	m := map[string]string{}
	for _, p := range [][2]string{{"Boolean", "Z"}, {"Char", "C"}, {"Byte", "B"}, {"Short", "S"}, {"Int", "I"}, {"Float", "F"}, {"Long", "J"}, {"Double", "D"}} {
		m["kotlin/"+p[0]] = p[1]
		m["kotlin/"+p[0]+"Array"] = "[" + p[1]
	}
	m["kotlin/Unit"] = "V"
	add := func(k, j string) { m["kotlin/"+k] = "L" + j + ";" }
	add("Any", "java/lang/Object")
	add("Nothing", "java/lang/Void")
	add("Annotation", "java/lang/annotation/Annotation")
	for _, k := range []string{"String", "CharSequence", "Throwable", "Cloneable", "Number", "Comparable", "Enum"} {
		add(k, "java/lang/"+k)
	}
	for _, k := range []string{"Iterator", "Collection", "List", "Set", "Map", "ListIterator"} {
		add("collections/"+k, "java/util/"+k)
		add("collections/Mutable"+k, "java/util/"+k)
	}
	add("collections/Iterable", "java/lang/Iterable")
	add("collections/MutableIterable", "java/lang/Iterable")
	add("collections/Map.Entry", "java/util/Map$Entry")
	add("collections/MutableMap.MutableEntry", "java/util/Map$Entry")
	for i := 0; i <= 22; i++ {
		add(fmt.Sprintf("Function%d", i), fmt.Sprintf("kotlin/jvm/functions/Function%d", i))
		add(fmt.Sprintf("reflect/KFunction%d", i), "kotlin/reflect/KFunction")
	}
	for _, k := range []string{"Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Enum"} {
		add(k+".Companion", "kotlin/jvm/internal/"+k+"CompanionObject")
	}
	return m
})

// mapClass is ClassMapperLite.mapClass: class id string (org/foo/Bar.Inner) -> JVM descriptor.
func mapClass(classID string) string {
	if d, ok := classMapperLite()[classID]; ok {
		return d
	}
	return "L" + strings.ReplaceAll(classID, ".", "$") + ";"
}

var specialAnnotations = sync.OnceValue(func() map[sema.ClassId]bool {
	m := map[sema.ClassId]bool{}
	for _, s := range []string{"kotlin/Metadata", "org/jetbrains/annotations/NotNull", "org/jetbrains/annotations/Nullable",
		"java/lang/annotation/Target", "java/lang/annotation/Retention", "java/lang/annotation/Documented"} {
		m[sema.ParseClassId(s)] = true
	}
	return m
})

// isSpecialAnnotation is SpecialJvmAnnotations.SPECIAL_ANNOTATIONS.
func isSpecialAnnotation(id sema.ClassId) bool { return specialAnnotations()[id] }

const (
	// repeatableAnnotationContainerName is JvmAbi.REPEATABLE_ANNOTATION_CONTAINER_NAME.
	repeatableAnnotationContainerName = "Container"
	// repeatableContainerMetaAnnotationDesc is JvmAbi.REPEATABLE_ANNOTATION_CONTAINER_META_ANNOTATION.
	repeatableContainerMetaAnnotationDesc = "Lkotlin/jvm/internal/RepeatableContainer;"
	// delegatedPropertyNameSuffix is JvmAbi.DELEGATED_PROPERTY_NAME_SUFFIX.
	delegatedPropertyNameSuffix = "$delegate"
	// defaultImplsClassName is JvmAbi.DEFAULT_IMPLS_CLASS_NAME.
	defaultImplsClassName = "DefaultImpls"
)
