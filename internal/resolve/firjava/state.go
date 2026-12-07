package firjava

// Port of JavaTypeEnhancementState.kt, Jsr305Settings.kt, ReportLevel.kt,
// JavaNullabilityAnnotationsStatus.kt and JavaNullabilityAnnotationSettings.kt via
// crates/kestrel_resolve/src/java/enhancement/state.rs. -Xjsr305, -Xnullability-annotations and
// -Xjspecify-annotations are the configuration points; the defaults depend on the language
// version.

import (
	"sync"

	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/sema/typesystem"
)

// ReportLevel is ReportLevel.
type ReportLevel uint8

const (
	ReportIgnore ReportLevel = iota
	ReportWarn
	ReportStrict
)

// ReportLevelByDescription is findByDescription.
func ReportLevelByDescription(d string) (ReportLevel, bool) {
	switch d {
	case "ignore":
		return ReportIgnore, true
	case "warn":
		return ReportWarn, true
	case "strict":
		return ReportStrict, true
	}
	return 0, false
}

// Jsr305Settings is Jsr305Settings.
type Jsr305Settings struct {
	GlobalLevel ReportLevel
	// MigrationLevel is valid when HasMigrationLevel.
	MigrationLevel                        ReportLevel
	HasMigrationLevel                     bool
	UserDefinedLevelForSpecificAnnotation map[sema.FqName]ReportLevel
}

// IsDisabled is isDisabled.
func (s *Jsr305Settings) IsDisabled() bool {
	return s.GlobalLevel == ReportIgnore && s.HasMigrationLevel && s.MigrationLevel == ReportIgnore &&
		len(s.UserDefinedLevelForSpecificAnnotation) == 0
}

// nullabilityAnnotationsStatus is JavaNullabilityAnnotationsStatus.
type nullabilityAnnotationsStatus struct {
	before   ReportLevel
	since    typesystem.LanguageVersion
	hasSince bool
	after    ReportLevel
}

var defaultStatus = nullabilityAnnotationsStatus{ReportStrict, typesystem.LanguageVersion{Major: 1, Minor: 0}, true, ReportStrict}

func (s nullabilityAnnotationsStatus) level(v typesystem.LanguageVersion) ReportLevel {
	if s.hasSince && s.since.AtMost(v) {
		return s.after
	}
	return s.before
}

var nullabilityAnnotationSettings = sync.OnceValue(func() map[sema.FqName]nullabilityAnnotationsStatus {
	warnThenStrict := func(major, minor uint8) nullabilityAnnotationsStatus {
		return nullabilityAnnotationsStatus{ReportWarn, typesystem.LanguageVersion{Major: major, Minor: minor}, true, ReportStrict}
	}
	warn := nullabilityAnnotationsStatus{before: ReportWarn, after: ReportWarn}
	m := map[sema.FqName]nullabilityAnnotationsStatus{}
	for _, p := range []string{"org.jetbrains.annotations", "kotlin.annotations.jvm", "androidx.annotation", "android.support.annotation",
		"android.annotation", "com.android.annotations", "org.eclipse.jdt.annotation", "org.checkerframework.checker.nullness.qual",
		"org.checkerframework.checker.nullness.compatqual", "javax.annotation", "edu.umd.cs.findbugs.annotations",
		"io.reactivex.annotations", "lombok"} {
		m[sema.ParseFqName(p)] = defaultStatus
	}
	m[sema.ParseFqName("androidx.annotation.RecentlyNullable")] = warn
	m[sema.ParseFqName("androidx.annotation.RecentlyNonNull")] = warn
	for p, v := range map[string][2]uint8{"org.jspecify.nullness": {2, 1}, "org.jspecify.annotations": {2, 1},
		"io.reactivex.rxjava3.annotations": {1, 8}, "jakarta.annotation": {2, 4}, "org.jetbrains.annotations.Unmodifiable": {2, 5},
		"org.jetbrains.annotations.UnmodifiableView": {2, 5}, "io.vertx.codegen.annotations": {2, 5}, "org.chromium.build.annotations": {2, 7}} {
		m[sema.ParseFqName(p)] = warnThenStrict(v[0], v[1])
	}
	return m
})

// findValueForMostSpecificFqName is the value of the longest prefix of fq in m.
func findValueForMostSpecificFqName[T any](fq sema.FqName, m map[sema.FqName]T) (T, bool) {
	for c := fq; ; {
		if v, ok := m[c]; ok {
			return v, true
		}
		p, ok := c.Parent()
		if !ok {
			var zero T
			return zero, false
		}
		c = p
	}
}

// EnhancementState is JavaTypeEnhancementState.
type EnhancementState struct {
	Jsr305 Jsr305Settings
	// ConfiguredReportLevels are -Xnullability-annotations=@<fq name>:<level> (and
	// -Xjspecify-annotations).
	ConfiguredReportLevels map[sema.FqName]ReportLevel
	// KotlinVersion is the version the defaults are computed for.
	KotlinVersion typesystem.LanguageVersion
}

// DefaultEnhancementState is JavaTypeEnhancementState.getDefault(kotlinVersion).
func DefaultEnhancementState(v typesystem.LanguageVersion) EnhancementState {
	// JSR_305_DEFAULT_SETTINGS = (WARN, sinceVersion = null); getDefaultMigrationJsr305ReportLevelForGivenGlobal(WARN) = null.
	return EnhancementState{Jsr305: Jsr305Settings{GlobalLevel: ReportWarn}, KotlinVersion: v}
}

// ReportLevelForAnnotation is getReportLevelForAnnotation.
func (s *EnhancementState) ReportLevelForAnnotation(annotation sema.FqName) ReportLevel {
	if l, ok := findValueForMostSpecificFqName(annotation, s.ConfiguredReportLevels); ok {
		return l
	}
	if st, ok := findValueForMostSpecificFqName(annotation, nullabilityAnnotationSettings()); ok {
		return st.level(s.KotlinVersion)
	}
	return ReportIgnore
}

// DisabledDefaultAnnotations is disabledDefaultAnnotations.
func (s *EnhancementState) DisabledDefaultAnnotations() bool {
	return s.Jsr305.IsDisabled() || s.ReportLevelForAnnotation(JvmAnnotationNames().JspecifyAnnotationsPackage) == ReportIgnore
}
