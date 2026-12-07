package firjava

// Port of JvmAnnotationNames.kt / JvmAnnotationNames.java (the names the Java facade and
// enhancement consult) via crates/kestrel_resolve/src/java/annotation_names.rs.

import (
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

type fqSet map[sema.FqName]bool

func fqs(names ...sema.FqName) fqSet {
	s := fqSet{}
	for _, n := range names {
		s[n] = true
	}
	return s
}

// AnnotationNames are the annotation names, interned once.
type AnnotationNames struct {
	JetbrainsNotNull, JetbrainsNullable, JetbrainsMutable, JetbrainsReadOnly           sema.FqName
	JetbrainsUnmodifiable, JetbrainsUnmodifiableView, ReadOnly, Mutable                sema.FqName
	PurelyImplements, EnhancedNullability, EnhancedMutability, UnderMigration          sema.FqName
	Target, Retention, Deprecated, Documented, Repeatable                              sema.FqName
	JspecifyOldNullable, JspecifyOldNullMarked, JspecifyOldNullnessUnspecified         sema.FqName
	JspecifyNonNull, JspecifyNullable, JspecifyNullMarked, JspecifyNullnessUnspecified sema.FqName
	JspecifyNullUnmarked                                                               sema.FqName
	ChromiumNonNull, ChromiumNullable, ChromiumNullMarked, ChromiumNullUnmarked        sema.FqName
	JavaxTypeQualifier, JavaxTypeQualifierNickname, JavaxTypeQualifierDefault          sema.FqName
	JavaxNonnull, JavaxNullable, JavaxCheckForNull                                     sema.FqName
	JavaxParametersAreNonnullByDefault, JavaxParametersAreNullableByDefault            sema.FqName
	// BuiltInTypeQualifierAnnotations is BUILT_IN_TYPE_QUALIFIER_ANNOTATIONS.
	BuiltInTypeQualifierAnnotations [2]sema.FqName
	// NotNullAnnotations is NOT_NULL_ANNOTATIONS (javax.annotation.Nonnull is handled apart).
	NotNullAnnotations, NullableAnnotations, ForceFlexibilityAnnotations fqSet
	ReadOnlyAnnotations, MutableAnnotations                              fqSet
	JspecifyOldAnnotationsPackage, JspecifyAnnotationsPackage            sema.FqName
}

// JvmAnnotationNames is the process-wide set of names.
var JvmAnnotationNames = sync.OnceValue(func() *AnnotationNames {
	fq := sema.ParseFqName
	n := &AnnotationNames{
		JetbrainsNotNull: fq("org.jetbrains.annotations.NotNull"), JetbrainsNullable: fq("org.jetbrains.annotations.Nullable"),
		JetbrainsMutable: fq("org.jetbrains.annotations.Mutable"), JetbrainsReadOnly: fq("org.jetbrains.annotations.ReadOnly"),
		JetbrainsUnmodifiable: fq("org.jetbrains.annotations.Unmodifiable"), JetbrainsUnmodifiableView: fq("org.jetbrains.annotations.UnmodifiableView"),
		ReadOnly: fq("kotlin.annotations.jvm.ReadOnly"), Mutable: fq("kotlin.annotations.jvm.Mutable"),
		PurelyImplements: fq("kotlin.jvm.PurelyImplements"), EnhancedNullability: fq("kotlin.jvm.internal.EnhancedNullability"),
		EnhancedMutability: fq("kotlin.jvm.internal.EnhancedMutability"), UnderMigration: fq("kotlin.annotations.jvm.UnderMigration"),
		Target: fq("java.lang.annotation.Target"), Retention: fq("java.lang.annotation.Retention"), Deprecated: fq("java.lang.Deprecated"),
		Documented: fq("java.lang.annotation.Documented"), Repeatable: fq("java.lang.annotation.Repeatable"),
		JspecifyOldNullable: fq("org.jspecify.nullness.Nullable"), JspecifyOldNullMarked: fq("org.jspecify.nullness.NullMarked"),
		JspecifyOldNullnessUnspecified: fq("org.jspecify.nullness.NullnessUnspecified"),
		JspecifyNonNull:                fq("org.jspecify.annotations.NonNull"), JspecifyNullable: fq("org.jspecify.annotations.Nullable"),
		JspecifyNullMarked: fq("org.jspecify.annotations.NullMarked"), JspecifyNullnessUnspecified: fq("org.jspecify.annotations.NullnessUnspecified"),
		JspecifyNullUnmarked: fq("org.jspecify.annotations.NullUnmarked"),
		ChromiumNonNull:      fq("org.chromium.build.annotations.NonNull"), ChromiumNullable: fq("org.chromium.build.annotations.Nullable"),
		ChromiumNullMarked: fq("org.chromium.build.annotations.NullMarked"), ChromiumNullUnmarked: fq("org.chromium.build.annotations.NullUnmarked"),
		JavaxTypeQualifier: fq("javax.annotation.meta.TypeQualifier"), JavaxTypeQualifierNickname: fq("javax.annotation.meta.TypeQualifierNickname"),
		JavaxTypeQualifierDefault: fq("javax.annotation.meta.TypeQualifierDefault"),
		JavaxNonnull:              fq("javax.annotation.Nonnull"), JavaxNullable: fq("javax.annotation.Nullable"), JavaxCheckForNull: fq("javax.annotation.CheckForNull"),
		JavaxParametersAreNonnullByDefault:  fq("javax.annotation.ParametersAreNonnullByDefault"),
		JavaxParametersAreNullableByDefault: fq("javax.annotation.ParametersAreNullableByDefault"),
		JspecifyOldAnnotationsPackage:       fq("org.jspecify.nullness"), JspecifyAnnotationsPackage: fq("org.jspecify.annotations"),
	}
	n.BuiltInTypeQualifierAnnotations = [2]sema.FqName{n.JavaxNonnull, n.JavaxCheckForNull}
	n.NotNullAnnotations = fqs(n.JetbrainsNotNull, n.JspecifyNonNull, fq("android.annotation.NonNull"), fq("androidx.annotation.NonNull"),
		fq("androidx.annotation.RecentlyNonNull"), fq("android.support.annotation.NonNull"), fq("com.android.annotations.NonNull"),
		fq("org.checkerframework.checker.nullness.compatqual.NonNullDecl"), fq("org.checkerframework.checker.nullness.qual.NonNull"),
		fq("edu.umd.cs.findbugs.annotations.NonNull"), fq("io.reactivex.annotations.NonNull"), fq("io.reactivex.rxjava3.annotations.NonNull"),
		fq("org.eclipse.jdt.annotation.NonNull"), fq("lombok.NonNull"), fq("jakarta.annotation.Nonnull"), n.ChromiumNonNull)
	n.NullableAnnotations = fqs(n.JetbrainsNullable, n.JspecifyOldNullable, n.JspecifyNullable, n.JavaxNullable, n.JavaxCheckForNull,
		fq("android.annotation.Nullable"), fq("androidx.annotation.Nullable"), fq("androidx.annotation.RecentlyNullable"),
		fq("android.support.annotation.Nullable"), fq("com.android.annotations.Nullable"),
		fq("org.checkerframework.checker.nullness.compatqual.NullableDecl"), fq("org.checkerframework.checker.nullness.qual.Nullable"),
		fq("edu.umd.cs.findbugs.annotations.Nullable"), fq("edu.umd.cs.findbugs.annotations.PossiblyNull"),
		fq("edu.umd.cs.findbugs.annotations.CheckForNull"), fq("io.reactivex.annotations.Nullable"), fq("io.reactivex.rxjava3.annotations.Nullable"),
		fq("org.eclipse.jdt.annotation.Nullable"), fq("jakarta.annotation.Nullable"), fq("io.vertx.codegen.annotations.Nullable"), n.ChromiumNullable)
	n.ForceFlexibilityAnnotations = fqs(n.JspecifyOldNullnessUnspecified, n.JspecifyNullnessUnspecified)
	n.ReadOnlyAnnotations = fqs(n.JetbrainsReadOnly, n.ReadOnly, n.JetbrainsUnmodifiable, n.JetbrainsUnmodifiableView)
	n.MutableAnnotations = fqs(n.JetbrainsMutable, n.Mutable)
	return n
})
