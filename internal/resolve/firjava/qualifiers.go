package firjava

// Port of typeQualifiers.kt, typeEnhancementUtils.kt, WithMigrationStatus.kt,
// TypeComponentPosition.kt, JavaDefaultQualifiers.kt, JavaTypeQualifiersByElementType.kt and
// AnnotationQualifierApplicabilityType.kt via
// crates/kestrel_resolve/src/java/enhancement/qualifiers.rs.

// NullabilityQualifier is NullabilityQualifier; 0 is none. The order matters: T! < T? < T.
type NullabilityQualifier uint8

const (
	NullabilityNone NullabilityQualifier = iota
	ForceFlexibility
	Nullable
	NotNull
)

// MutabilityQualifier is MutabilityQualifier; 0 is none.
type MutabilityQualifier uint8

const (
	MutabilityNone MutabilityQualifier = iota
	ReadOnly
	Mutable
)

// NullabilityWithMigration is WithMigrationStatus<NullabilityQualifier>.
type NullabilityWithMigration struct {
	Qualifier        NullabilityQualifier
	IsForWarningOnly bool
}

// MutabilityWithMigration is WithMigrationStatus<MutabilityQualifier>.
type MutabilityWithMigration struct {
	Qualifier        MutabilityQualifier
	IsForWarningOnly bool
}

// TypeQualifiers is JavaTypeQualifiers.
type TypeQualifiers struct {
	Nullability                      NullabilityQualifier
	Mutability                       MutabilityQualifier
	DefinitelyNotNull                bool
	IsNullabilityQualifierForWarning bool
	IsMutabilityQualifierForWarning  bool
}

func (q *TypeQualifiers) nullabilityForErrors() NullabilityQualifier {
	if q.IsNullabilityQualifierForWarning {
		return NullabilityNone
	}
	return q.Nullability
}

func (q *TypeQualifiers) mutabilityForErrors() MutabilityQualifier {
	if q.IsMutabilityQualifierForWarning {
		return MutabilityNone
	}
	return q.Mutability
}

func (q *TypeQualifiers) isDefinitelyNotNullAndSameSeverity(forWarning bool) bool {
	return q.IsNullabilityQualifierForWarning == forWarning && q.DefinitelyNotNull
}

// distinct is toSet() preserving first occurrences (0 values are skipped).
func distinct[T comparable](items []T) []T {
	var zero T
	var out []T
	for _, i := range items {
		if i != zero && !contains(out, i) {
			out = append(out, i)
		}
	}
	return out
}

func contains[T comparable](s []T, v T) bool {
	for _, x := range s {
		if x == v {
			return true
		}
	}
	return false
}

// ComputeQualifiersForOverride is computeQualifiersForOverride.
func (q *TypeQualifiers) ComputeQualifiersForOverride(supers []TypeQualifiers, isCovariant, isForVarargParameter, ignoreDeclarationNullabilityAnnotations bool) TypeQualifiers {
	collectN := func(f func(*TypeQualifiers) NullabilityQualifier) []NullabilityQualifier {
		s := make([]NullabilityQualifier, len(supers))
		for i := range supers {
			s[i] = f(&supers[i])
		}
		return distinct(s)
	}
	collectM := func(f func(*TypeQualifiers) MutabilityQualifier) []MutabilityQualifier {
		s := make([]MutabilityQualifier, len(supers))
		for i := range supers {
			s[i] = f(&supers[i])
		}
		return distinct(s)
	}
	newNullabilityForErrors := selectNullability(collectN((*TypeQualifiers).nullabilityForErrors), q.nullabilityForErrors(), isCovariant)
	newNullability := newNullabilityForErrors
	if newNullability == NullabilityNone {
		newNullability = selectNullability(collectN(func(s *TypeQualifiers) NullabilityQualifier { return s.Nullability }), q.Nullability, isCovariant)
	}
	realNullability := newNullability
	if ignoreDeclarationNullabilityAnnotations || (isForVarargParameter && newNullability == Nullable) {
		realNullability = NullabilityNone
	}
	isNullabilityForWarning := realNullability != NullabilityNone && newNullabilityForErrors == NullabilityNone
	definitelyNotNull := false
	if realNullability == NotNull {
		definitelyNotNull = q.isDefinitelyNotNullAndSameSeverity(isNullabilityForWarning)
		for i := range supers {
			definitelyNotNull = definitelyNotNull || supers[i].isDefinitelyNotNullAndSameSeverity(isNullabilityForWarning)
		}
	}
	newMutabilityForErrors := selectQualifier(collectM((*TypeQualifiers).mutabilityForErrors), Mutable, ReadOnly, q.mutabilityForErrors(), isCovariant)
	newMutability := newMutabilityForErrors
	if newMutability == MutabilityNone {
		newMutability = selectQualifier(collectM(func(s *TypeQualifiers) MutabilityQualifier { return s.Mutability }), Mutable, ReadOnly, q.Mutability, isCovariant)
	}
	return TypeQualifiers{Nullability: realNullability, Mutability: newMutability, DefinitelyNotNull: definitelyNotNull,
		IsNullabilityQualifierForWarning: isNullabilityForWarning,
		IsMutabilityQualifierForWarning:  newMutability != MutabilityNone && newMutabilityForErrors == MutabilityNone}
}

// selectQualifier is Set<T>.select(low, high, own, isCovariant); the zero value is none.
func selectQualifier[T comparable](set []T, low, high, own T, isCovariant bool) T {
	var none T
	if isCovariant {
		super := none
		if contains(set, low) {
			super = low
		} else if contains(set, high) {
			super = high
		}
		if super == low && own == high {
			return none
		}
		if own != none {
			return own
		}
		return super
	}
	// Invariant: the qualifier everybody agrees upon, if there is exactly one.
	effective := append([]T(nil), set...)
	if own != none && !contains(effective, own) {
		effective = append(effective, own)
	}
	if len(effective) == 1 {
		return effective[0]
	}
	return none
}

func selectNullability(set []NullabilityQualifier, own NullabilityQualifier, isCovariant bool) NullabilityQualifier {
	if own == ForceFlexibility {
		return ForceFlexibility
	}
	return selectQualifier(set, NotNull, Nullable, own, isCovariant)
}

// TypeComponentPosition is TypeComponentPosition.
type TypeComponentPosition uint8

const (
	FlexibleLower TypeComponentPosition = iota
	FlexibleUpper
	Inflexible
)

func (p TypeComponentPosition) shouldEnhance() bool { return p != Inflexible }

// ApplicabilityType is AnnotationQualifierApplicabilityType.
type ApplicabilityType uint8

const (
	ApplicabilityMethodReturnType ApplicabilityType = iota
	ApplicabilityValueParameter
	ApplicabilityField
	ApplicabilityTypeUse
	ApplicabilityTypeParameterBounds
	ApplicabilityTypeParameter
	applicabilityCount
)

// applicabilityByJavaTarget is JAVA_APPLICABILITY_TYPES[javaTarget].
func applicabilityByJavaTarget(target string) (ApplicabilityType, bool) {
	switch target {
	case "METHOD":
		return ApplicabilityMethodReturnType, true
	case "PARAMETER":
		return ApplicabilityValueParameter, true
	case "FIELD":
		return ApplicabilityField, true
	case "TYPE_USE":
		return ApplicabilityTypeUse, true
	case "TYPE_PARAMETER":
		return ApplicabilityTypeParameter, true
	}
	return 0, false
}

// ApplicabilitySet is a set of applicability types.
type ApplicabilitySet uint8

func applicabilityOf(types ...ApplicabilityType) ApplicabilitySet {
	var s ApplicabilitySet
	for _, t := range types {
		s |= 1 << t
	}
	return s
}

func (s ApplicabilitySet) Contains(t ApplicabilityType) bool { return s&(1<<t) != 0 }

// allIfTypeUse: JSR-305 TYPE_USE defaults apply to everything but type parameter bounds.
func (s ApplicabilitySet) allIfTypeUse() ApplicabilitySet {
	if !s.Contains(ApplicabilityTypeUse) {
		return s
	}
	all := ApplicabilitySet(1<<applicabilityCount-1) &^ (1 << ApplicabilityTypeParameterBounds)
	return all | s
}

// DefaultQualifiers is JavaDefaultQualifiers.
type DefaultQualifiers struct {
	NullabilityQualifier         NullabilityWithMigration
	QualifierApplicabilityTypes  ApplicabilitySet
	DefinitelyNotNull            bool
	PreferQualifierOverBound     bool
	PreferQualifierOverSupertype bool
}

func newDefaultQualifiers(q NullabilityWithMigration, applicability ApplicabilitySet) DefaultQualifiers {
	return DefaultQualifiers{NullabilityQualifier: q, QualifierApplicabilityTypes: applicability, DefinitelyNotNull: q.Qualifier == NotNull}
}

// jspecifyApplicability is APPLICABILITY_OF_JSPECIFY_DEFAULTS.
var jspecifyApplicability = applicabilityOf(ApplicabilityField, ApplicabilityMethodReturnType, ApplicabilityValueParameter,
	ApplicabilityTypeParameterBounds, ApplicabilityTypeUse)

// builtInTypeQualifierDefault is BUILT_IN_TYPE_QUALIFIER_DEFAULT_ANNOTATIONS (JSpecify,
// Chromium and javax defaults).
func builtInTypeQualifierDefault(fq string) (DefaultQualifiers, bool) {
	switch fq {
	case "org.jspecify.nullness.NullMarked", "org.jspecify.annotations.NullMarked", "org.chromium.build.annotations.NullMarked":
		return DefaultQualifiers{NullabilityQualifier: NullabilityWithMigration{Qualifier: NotNull}, QualifierApplicabilityTypes: jspecifyApplicability,
			PreferQualifierOverBound: true, PreferQualifierOverSupertype: true}, true
	case "org.jspecify.annotations.NullUnmarked", "org.chromium.build.annotations.NullUnmarked":
		return DefaultQualifiers{NullabilityQualifier: NullabilityWithMigration{Qualifier: ForceFlexibility}, QualifierApplicabilityTypes: jspecifyApplicability,
			PreferQualifierOverBound: true, PreferQualifierOverSupertype: true}, true
	case "javax.annotation.ParametersAreNonnullByDefault":
		return newDefaultQualifiers(NullabilityWithMigration{Qualifier: NotNull}, applicabilityOf(ApplicabilityValueParameter)), true
	case "javax.annotation.ParametersAreNullableByDefault":
		return newDefaultQualifiers(NullabilityWithMigration{Qualifier: Nullable}, applicabilityOf(ApplicabilityValueParameter)), true
	}
	return DefaultQualifiers{}, false
}

// isJspecifyOrChromiumDefault: JSPECIFY_DEFAULT_ANNOTATIONS or CHROMIUM_DEFAULT_ANNOTATIONS.
func isJspecifyOrChromiumDefault(fq string) bool {
	switch fq {
	case "org.jspecify.nullness.NullMarked", "org.jspecify.annotations.NullMarked", "org.jspecify.annotations.NullUnmarked",
		"org.chromium.build.annotations.NullMarked", "org.chromium.build.annotations.NullUnmarked":
		return true
	}
	return false
}

// QualifiersByElementType is JavaTypeQualifiersByElementType (nil entries: none).
type QualifiersByElementType struct {
	DefaultQualifiers [applicabilityCount]*DefaultQualifiers
}

func (q *QualifiersByElementType) Get(t ApplicabilityType) *DefaultQualifiers {
	if q == nil {
		return nil
	}
	return q.DefaultQualifiers[t]
}
