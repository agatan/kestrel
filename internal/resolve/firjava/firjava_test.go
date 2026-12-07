package firjava

import (
	"testing"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func TestClassMap(t *testing.T) {
	m := JavaToKotlin()
	if c, ok := m.MapJavaToKotlin(sema.ParseFqName("java.util.Map.Entry")); !ok || c != cid("kotlin/collections/Map.Entry") {
		t.Error("Map.Entry")
	}
	if c, ok := m.MapJavaToKotlin(sema.ParseFqName("java.lang.Integer")); !ok || c != cid("kotlin/Int") {
		t.Error("Integer")
	}
	if _, ok := m.MapJavaToKotlin(sema.ParseFqName("java.lang.Void")); ok {
		t.Error("Void is not mapped to Kotlin")
	}
	for k, want := range map[string]string{"kotlin.Nothing": "java/lang/Void", "kotlin.Function23": "kotlin/jvm/functions/FunctionN",
		"kotlin.Function22": "kotlin/jvm/functions/Function22", "kotlin.collections.MutableList": "java/util/List"} {
		if c, ok := m.MapKotlinToJava(sema.ParseFqName(k)); !ok || c != cid(want) {
			t.Errorf("%s -> %v", k, c)
		}
	}
	if c, ok := m.ReadOnlyToMutable(cid("kotlin/collections/Map.Entry")); !ok || c != cid("kotlin/collections/MutableMap.MutableEntry") {
		t.Error("read-only to mutable")
	}
	if !m.IsReadOnly(sema.ParseFqName("kotlin.collections.List")) || !m.IsMutable(sema.ParseFqName("kotlin.collections.MutableMap.MutableEntry")) {
		t.Error("mutability")
	}
	if len(m.ReadOnlyAsJava()) != 8 {
		t.Error("read-only as Java")
	}
}

func TestEnhancementStateDefaults(t *testing.T) {
	s := DefaultEnhancementState(ts.Kotlin23)
	for fq, want := range map[string]ReportLevel{"org.jetbrains.annotations.NotNull": ReportStrict, "org.jspecify.annotations.Nullable": ReportStrict,
		"jakarta.annotation.Nullable": ReportWarn, "androidx.annotation.RecentlyNullable": ReportWarn, "androidx.annotation.Nullable": ReportStrict,
		"org.jetbrains.annotations.Unmodifiable": ReportWarn, "com.example.Nullable": ReportIgnore} {
		if got := s.ReportLevelForAnnotation(sema.ParseFqName(fq)); got != want {
			t.Errorf("%s: %v, want %v", fq, got, want)
		}
	}
	if s.DisabledDefaultAnnotations() || s.Jsr305.IsDisabled() {
		t.Error("defaults disabled")
	}
	s25 := DefaultEnhancementState(ts.Kotlin25)
	if s25.ReportLevelForAnnotation(sema.ParseFqName("jakarta.annotation.Nonnull")) != ReportStrict {
		t.Error("jakarta in 2.5")
	}
}

func TestOverrideQualifierSelection(t *testing.T) {
	own := TypeQualifiers{}
	nn := TypeQualifiers{Nullability: NotNull}
	n := TypeQualifiers{Nullability: Nullable}
	// Covariant (return types): the supertype's not-null wins over an unannotated override.
	if q := own.ComputeQualifiersForOverride([]TypeQualifiers{nn}, true, false, false); q.Nullability != NotNull {
		t.Error("covariant inherit")
	}
	// A nullable override of a not-null return type is dropped.
	if q := n.ComputeQualifiersForOverride([]TypeQualifiers{nn}, true, false, false); q.Nullability != NullabilityNone {
		t.Error("covariant conflict")
	}
	// Invariant (parameters): conflicting qualifiers are discarded.
	if q := nn.ComputeQualifiersForOverride([]TypeQualifiers{n}, false, false, false); q.Nullability != NullabilityNone {
		t.Error("invariant conflict")
	}
	if q := own.ComputeQualifiersForOverride([]TypeQualifiers{n}, false, false, false); q.Nullability != Nullable {
		t.Error("invariant inherit")
	}
	// Nullable varargs are not enhanced.
	if q := n.ComputeQualifiersForOverride(nil, false, true, false); q.Nullability != NullabilityNone {
		t.Error("vararg")
	}
}

func TestPredefinedKeys(t *testing.T) {
	m := predefinedFunctionEnhancementInfoBySignature()
	merge := m["java/util/Map.merge(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;"]
	if merge == nil || merge.ParametersInfo[1][0] != qNotNullable {
		t.Fatal("Map.merge")
	}
	if m["java/util/function/Predicate.test(Ljava/lang/Object;)Z"] == nil || !m["java/util/Collection.stream()Ljava/util/stream/Stream;"].MustUseReturnValue {
		t.Error("keys")
	}
	addFirst := m["java/util/List.addFirst(Ljava/lang/Object;)V"]
	if w := addFirst.forLanguageVersion(ts.Kotlin20); !w.ParametersInfo[0][0].IsNullabilityQualifierForWarning {
		t.Error("warnings before 2.1")
	}
	if e := addFirst.forLanguageVersion(ts.Kotlin21); e.ParametersInfo[0][0].IsNullabilityQualifierForWarning {
		t.Error("errors since 2.1")
	}
}

func TestGoroutineGuard(t *testing.T) {
	var p progressSet
	s := sema.ClassSymbol(42)
	inner := true
	if !p.guarded(s, func() { inner = p.guarded(s, func() {}) }) || inner {
		t.Error("recursive request not detected")
	}
	done := make(chan bool)
	p.guarded(s, func() {
		go func() { done <- p.guarded(s, func() {}) }()
		if !<-done {
			t.Error("another goroutine was refused")
		}
	})
}
