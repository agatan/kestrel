// Package firjava is the Java support of the resolver: a port of compiler/fir/fir-jvm
// (org.jetbrains.kotlin.fir.java) and the shared Java loading code of
// core/compiler.common.jvm (org.jetbrains.kotlin.load.java) of kotlinc 2.4.21 (Kotlin project,
// Apache License 2.0), via crates/kestrel_resolve/src/java.
package firjava

// Port of JavaToKotlinClassMap.kt via crates/kestrel_resolve/src/java/class_map.rs. The
// FqNameUnsafe-keyed maps of upstream are keyed by FqName (there are no unsafe names).

import (
	"fmt"
	"strconv"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

// PlatformMutabilityMapping is JavaToKotlinClassMap.PlatformMutabilityMapping.
type PlatformMutabilityMapping struct {
	JavaClass, KotlinReadOnly, KotlinMutable sema.ClassId
}

// ClassMap is JavaToKotlinClassMap.
type ClassMap struct {
	javaToKotlin, kotlinToJava                       map[sema.FqName]sema.ClassId
	mutableToReadOnly, readOnlyToMutable             map[sema.FqName]sema.FqName
	mutableToReadOnlyClassID, readOnlyToMutableClass map[sema.ClassId]sema.ClassId
	mappedKotlin                                     map[sema.FqName]bool
	readOnlyJava                                     map[sema.FqName]bool
	readOnlyJavaShortNames                           map[sema.Name]bool
	MutabilityMappings                               []PlatformMutabilityMapping
	functionN, kFunction, kClass, classClass         sema.ClassId
}

const (
	bigArity                       = 23
	numberedFunctionPrefix         = "kotlin.Function"
	numberedKFunctionPrefix        = "kotlin.reflect.KFunction"
	numberedSuspendFunctionPrefix  = "kotlin.coroutines.SuspendFunction"
	numberedKSuspendFunctionPrefix = "kotlin.reflect.KSuspendFunction"
)

var cid = sema.ParseClassId

// JavaToKotlin is the process-wide JavaToKotlinClassMap object.
var JavaToKotlin = sync.OnceValue(buildClassMap)

func buildClassMap() *ClassMap {
	m := &ClassMap{javaToKotlin: map[sema.FqName]sema.ClassId{}, kotlinToJava: map[sema.FqName]sema.ClassId{},
		mutableToReadOnly: map[sema.FqName]sema.FqName{}, readOnlyToMutable: map[sema.FqName]sema.FqName{},
		mutableToReadOnlyClassID: map[sema.ClassId]sema.ClassId{}, readOnlyToMutableClass: map[sema.ClassId]sema.ClassId{},
		mappedKotlin: map[sema.FqName]bool{}, readOnlyJava: map[sema.FqName]bool{}, readOnlyJavaShortNames: map[sema.Name]bool{},
		functionN: cid("kotlin/jvm/functions/FunctionN"), kFunction: cid("kotlin/reflect/KFunction"),
		kClass: cid("kotlin/reflect/KClass"), classClass: cid("java/lang/Class")}
	for _, p := range [][2]string{
		{"java/lang/Object", "kotlin/Any"}, {"java/lang/String", "kotlin/String"}, {"java/lang/CharSequence", "kotlin/CharSequence"},
		{"java/lang/Throwable", "kotlin/Throwable"}, {"java/lang/Cloneable", "kotlin/Cloneable"}, {"java/lang/Number", "kotlin/Number"},
		{"java/lang/Comparable", "kotlin/Comparable"}, {"java/lang/Enum", "kotlin/Enum"}, {"java/lang/annotation/Annotation", "kotlin/Annotation"},
	} {
		m.add(cid(p[0]), cid(p[1]))
	}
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
		mp := PlatformMutabilityMapping{cid(p[0]), cid(p[1]), cid(p[2])}
		m.MutabilityMappings = append(m.MutabilityMappings, mp)
		m.add(mp.JavaClass, mp.KotlinReadOnly)
		m.addKotlinToJava(mp.KotlinMutable.FqName(), mp.JavaClass)
		m.mutableToReadOnlyClassID[mp.KotlinMutable] = mp.KotlinReadOnly
		m.readOnlyToMutableClass[mp.KotlinReadOnly] = mp.KotlinMutable
		ro, mu := mp.KotlinReadOnly.FqName(), mp.KotlinMutable.FqName()
		m.mutableToReadOnly[mu] = ro
		m.readOnlyToMutable[ro] = mu
	}
	for _, p := range [][2]string{{"Boolean", "Boolean"}, {"Character", "Char"}, {"Byte", "Byte"}, {"Short", "Short"},
		{"Integer", "Int"}, {"Float", "Float"}, {"Long", "Long"}, {"Double", "Double"}} {
		m.add(cid("java/lang/"+p[0]), cid("kotlin/"+p[1]))
	}
	for _, n := range []string{"Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Boolean", "Enum"} {
		m.add(cid("kotlin/jvm/internal/"+n+"CompanionObject"), cid("kotlin/"+n).Nested(sema.NewName("Companion")))
	}
	for i := range bigArity {
		m.add(cid(fmt.Sprintf("kotlin/jvm/functions/Function%d", i)), cid(fmt.Sprintf("kotlin/Function%d", i)))
		m.addKotlinToJava(sema.ParseFqName(numberedKFunctionPrefix+strconv.Itoa(i)), m.kFunction)
	}
	for i := range bigArity - 1 {
		m.addKotlinToJava(sema.ParseFqName(numberedKSuspendFunctionPrefix+strconv.Itoa(i)), m.kFunction)
	}
	for _, p := range [][2]string{{"AtomicInt", "AtomicInteger"}, {"AtomicLong", "AtomicLong"}, {"AtomicBoolean", "AtomicBoolean"},
		{"AtomicReference", "AtomicReference"}, {"AtomicIntArray", "AtomicIntegerArray"}, {"AtomicLongArray", "AtomicLongArray"},
		{"AtomicArray", "AtomicReferenceArray"}} {
		m.addKotlinToJava(sema.ParseFqName("kotlin.concurrent.atomics."+p[0]), cid("java/util/concurrent/atomic/"+p[1]))
	}
	m.addKotlinToJava(sema.ParseFqName("kotlin.Nothing"), cid("java/lang/Void"))
	for k := range m.readOnlyToMutable {
		j := m.kotlinToJava[k].FqName()
		m.readOnlyJava[j] = true
		m.readOnlyJavaShortNames[j.ShortName()] = true
	}
	return m
}

func (m *ClassMap) add(java, kotlin sema.ClassId) {
	m.javaToKotlin[java.FqName()] = kotlin
	m.addKotlinToJava(kotlin.FqName(), java)
}

func (m *ClassMap) addKotlinToJava(kotlin sema.FqName, java sema.ClassId) {
	m.mappedKotlin[kotlin] = true
	m.kotlinToJava[kotlin] = java
}

// MapJavaToKotlin is mapJavaToKotlin.
func (m *ClassMap) MapJavaToKotlin(fq sema.FqName) (sema.ClassId, bool) {
	c, ok := m.javaToKotlin[fq]
	return c, ok
}

// MapJavaToKotlinIncludingClassMapping also maps java.lang.Class to kotlin.reflect.KClass.
func (m *ClassMap) MapJavaToKotlinIncludingClassMapping(fq sema.FqName) (sema.ClassId, bool) {
	if fq == m.classClass.FqName() {
		return m.kClass, true
	}
	return m.MapJavaToKotlin(fq)
}

// MapKotlinToJava is mapKotlinToJava.
func (m *ClassMap) MapKotlinToJava(kotlin sema.FqName) (sema.ClassId, bool) {
	s := kotlin.String()
	if isKotlinFunctionWithBigArity(s, numberedFunctionPrefix, false) || isKotlinFunctionWithBigArity(s, numberedSuspendFunctionPrefix, true) {
		return m.functionN, true
	}
	if isKotlinFunctionWithBigArity(s, numberedKFunctionPrefix, false) || isKotlinFunctionWithBigArity(s, numberedKSuspendFunctionPrefix, true) {
		return m.kFunction, true
	}
	c, ok := m.kotlinToJava[kotlin]
	return c, ok
}

func (m *ClassMap) IsMappedKotlinClass(kotlin sema.ClassId) bool {
	return m.mappedKotlin[kotlin.FqName()]
}
func (m *ClassMap) IsJavaPlatformClass(fq sema.FqName) bool {
	_, ok := m.javaToKotlin[fq]
	return ok
}
func (m *ClassMap) MutableToReadOnlyFqName(fq sema.FqName) (sema.FqName, bool) {
	r, ok := m.mutableToReadOnly[fq]
	return r, ok
}
func (m *ClassMap) ReadOnlyToMutableFqName(fq sema.FqName) (sema.FqName, bool) {
	r, ok := m.readOnlyToMutable[fq]
	return r, ok
}
func (m *ClassMap) MutableToReadOnly(id sema.ClassId) (sema.ClassId, bool) {
	r, ok := m.mutableToReadOnlyClassID[id]
	return r, ok
}
func (m *ClassMap) ReadOnlyToMutable(id sema.ClassId) (sema.ClassId, bool) {
	r, ok := m.readOnlyToMutableClass[id]
	return r, ok
}
func (m *ClassMap) IsMutable(fq sema.FqName) bool {
	_, ok := m.mutableToReadOnly[fq]
	return ok
}
func (m *ClassMap) IsReadOnly(fq sema.FqName) bool {
	_, ok := m.readOnlyToMutable[fq]
	return ok
}

// IsReadOnlyAsJava: the FQ name of id is one of getReadOnlyAsJava() (built only for classes
// with one of their short names).
func (m *ClassMap) IsReadOnlyAsJava(id sema.ClassId) bool {
	return m.readOnlyJavaShortNames[id.ShortName()] && m.readOnlyJava[id.FqName()]
}

// ReadOnlyAsJava is getReadOnlyAsJava().
func (m *ClassMap) ReadOnlyAsJava() []sema.FqName {
	out := make([]sema.FqName, 0, len(m.readOnlyJava))
	for f := range m.readOnlyJava {
		out = append(out, f)
	}
	return out
}

func isKotlinFunctionWithBigArity(fq, prefix string, isSuspend bool) bool {
	arity, ok := strings.CutPrefix(fq, prefix)
	if !ok || strings.HasPrefix(arity, "0") {
		return false
	}
	n, err := strconv.ParseUint(arity, 10, 32)
	if err != nil {
		return false
	}
	cutOff := uint64(bigArity)
	if isSuspend {
		cutOff--
	}
	return n >= cutOff
}
