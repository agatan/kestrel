package firjava

// Port of AbstractAnnotationTypeQualifierResolver.kt and FirAnnotationTypeQualifierResolver.kt
// via crates/kestrel_resolve/src/java/enhancement/qualifier_resolver.rs. Annotations are resolved
// AnnotationValues; type-use annotations of cone types are known by class id only, which loses
// nothing the resolver reads (the only argument it inspects on a nullability annotation is
// javax.annotation.Nonnull.when, a declaration annotation). The resolved-nickname cache of
// upstream is not kept.

import (
	"github.com/agatan/kestrel/internal/sema"
)

// qualifierResolver is FirAnnotationTypeQualifierResolver of a session.
type qualifierResolver struct {
	session Session
}

func annotationFq(a *sema.AnnotationValue) sema.FqName { return a.ClassId.FqName() }

// enumArguments are the enum entry names of all arguments (resolved argument mappings never
// hold named-argument expressions, so onlyValue has no effect in K2).
func enumArguments(a *sema.AnnotationValue) []string {
	var out []string
	var collect func(v *sema.ConstValue)
	collect = func(v *sema.ConstValue) {
		switch v.Kind {
		case sema.ConstEnum:
			out = append(out, v.Name.String())
		case sema.ConstArray:
			for i := range v.Array {
				collect(&v.Array[i])
			}
		}
	}
	for i := range a.Arguments {
		collect(&a.Arguments[i].Value)
	}
	return out
}

func (r qualifierResolver) state() *EnhancementState { return &r.session.Settings().EnhancementState }

// metaAnnotations are the annotations of the annotation class.
func (r qualifierResolver) metaAnnotations(a *sema.AnnotationValue) []sema.AnnotationValue {
	as, _ := r.session.ClassAnnotations(a.ClassId)
	return as
}

func (r qualifierResolver) findMeta(a *sema.AnnotationValue, fq sema.FqName) *sema.AnnotationValue {
	ms := r.metaAnnotations(a)
	for i := range ms {
		if annotationFq(&ms[i]) == fq {
			return &ms[i]
		}
	}
	return nil
}

// resolveTypeQualifierAnnotation is resolveTypeQualifierAnnotation.
func (r qualifierResolver) resolveTypeQualifierAnnotation(a *sema.AnnotationValue) *sema.AnnotationValue {
	return r.resolveTypeQualifierAnnotationVisiting(a, nil)
}

// resolveTypeQualifierAnnotationVisiting: nicknames that annotate each other (directly or
// through others) resolve to nothing instead of recursing without end; visited are the
// nickname classes on the current path.
func (r qualifierResolver) resolveTypeQualifierAnnotationVisiting(a *sema.AnnotationValue, visited []sema.ClassId) *sema.AnnotationValue {
	n := JvmAnnotationNames()
	if r.state().Jsr305.IsDisabled() {
		return nil
	}
	fq := annotationFq(a)
	if fq == n.BuiltInTypeQualifierAnnotations[0] || fq == n.BuiltInTypeQualifierAnnotations[1] || r.findMeta(a, n.JavaxTypeQualifier) != nil {
		return a
	}
	if r.findMeta(a, n.JavaxTypeQualifierNickname) == nil || contains(visited, a.ClassId) {
		return nil
	}
	visited = append(visited, a.ClassId)
	ms := r.metaAnnotations(a)
	for i := range ms {
		if q := r.resolveTypeQualifierAnnotationVisiting(&ms[i], visited); q != nil {
			return q
		}
	}
	return nil
}

func (r qualifierResolver) resolveQualifierBuiltInDefaultAnnotation(a *sema.AnnotationValue, isForWarningOnly bool) (DefaultQualifiers, bool) {
	if r.state().DisabledDefaultAnnotations() {
		return DefaultQualifiers{}, false
	}
	q, ok := builtInTypeQualifierDefault(annotationFq(a).String())
	if !ok {
		return q, false
	}
	st := r.resolveDefaultAnnotationState(a)
	if st == ReportIgnore {
		return q, false
	}
	q.NullabilityQualifier.IsForWarningOnly = isForWarningOnly || st == ReportWarn
	return q, true
}

func (r qualifierResolver) resolveDefaultAnnotationState(a *sema.AnnotationValue) ReportLevel {
	fq := annotationFq(a)
	if isJspecifyOrChromiumDefault(fq.String()) {
		return r.state().ReportLevelForAnnotation(fq)
	}
	return r.resolveJsr305AnnotationState(a)
}

// resolveTypeQualifierDefaultAnnotation is resolveTypeQualifierDefaultAnnotation.
func (r qualifierResolver) resolveTypeQualifierDefaultAnnotation(a *sema.AnnotationValue) (*sema.AnnotationValue, ApplicabilitySet, bool) {
	n := JvmAnnotationNames()
	if r.state().Jsr305.IsDisabled() {
		return nil, 0, false
	}
	def := r.findMeta(a, n.JavaxTypeQualifierDefault)
	if def == nil {
		return nil, 0, false
	}
	var typeQualifier *sema.AnnotationValue
	ms := r.metaAnnotations(a)
	for i := range ms {
		if r.resolveTypeQualifierAnnotation(&ms[i]) != nil {
			typeQualifier = &ms[i]
			break
		}
	}
	if typeQualifier == nil {
		return nil, 0, false
	}
	var applicability ApplicabilitySet
	for _, e := range enumArguments(def) {
		if t, ok := applicabilityByJavaTarget(e); ok {
			applicability |= 1 << t
		}
	}
	return typeQualifier, applicability.allIfTypeUse(), true
}

var kotlinTargetFq = sema.ParseFqName("kotlin.annotation.Target")

// isTypeUseAnnotation: @Target(TYPE) (Java's TYPE_USE is mapped to Kotlin's TYPE).
func (r qualifierResolver) isTypeUseAnnotation(a *sema.AnnotationValue) bool {
	t := r.findMeta(a, kotlinTargetFq)
	return t != nil && contains(enumArguments(t), "TYPE")
}

// shouldPropagateNullability is shouldPropagateNullability.
func (r qualifierResolver) shouldPropagateNullability(a *sema.AnnotationValue) bool {
	n := JvmAnnotationNames()
	fq := annotationFq(a)
	return !(fq == n.JspecifyNonNull || fq == n.JspecifyNullable || fq == n.ChromiumNonNull || fq == n.ChromiumNullable)
}

func (r qualifierResolver) resolveJsr305AnnotationState(a *sema.AnnotationValue) ReportLevel {
	if l, ok := r.resolveJsr305CustomState(a); ok {
		return l
	}
	return r.state().Jsr305.GlobalLevel
}

func (r qualifierResolver) resolveJsr305CustomState(a *sema.AnnotationValue) (ReportLevel, bool) {
	st := r.state()
	if l, ok := st.Jsr305.UserDefinedLevelForSpecificAnnotation[annotationFq(a)]; ok {
		return l, true
	}
	um := r.findMeta(a, JvmAnnotationNames().UnderMigration)
	if um == nil {
		return 0, false
	}
	es := enumArguments(um)
	if len(es) == 0 {
		return 0, false
	}
	if st.Jsr305.HasMigrationLevel {
		return st.Jsr305.MigrationLevel, true
	}
	switch es[0] {
	case "STRICT":
		return ReportStrict, true
	case "WARN":
		return ReportWarn, true
	case "IGNORE":
		return ReportIgnore, true
	}
	return 0, false
}

func (r qualifierResolver) extractNullabilityOne(a *sema.AnnotationValue, forceWarning bool) (NullabilityWithMigration, bool) {
	if k, ok := r.knownNullability(a, forceWarning); ok {
		return k, true
	}
	tq := r.resolveTypeQualifierAnnotation(a)
	if tq == nil {
		return NullabilityWithMigration{}, false
	}
	st := r.resolveJsr305AnnotationState(a)
	if st == ReportIgnore {
		return NullabilityWithMigration{}, false
	}
	k, ok := r.knownNullability(tq, false)
	if !ok {
		return k, false
	}
	k.IsForWarningOnly = st == ReportWarn
	return k, true
}

// extractNullability is extractNullability(annotations) (forceWarning is only true for IDE
// external annotations, which are not loaded).
func (r qualifierResolver) extractNullability(as []sema.AnnotationValue) (NullabilityWithMigration, bool) {
	var found NullabilityWithMigration
	has := false
	for i := range as {
		e, ok := r.extractNullabilityOne(&as[i], false)
		var keep bool
		found, has, keep = mergeQualifier(found, has, e, ok, found == e, e.IsForWarningOnly, found.IsForWarningOnly)
		if !keep {
			return NullabilityWithMigration{}, false
		}
	}
	return found, has
}

func (r qualifierResolver) extractMutabilityOne(a *sema.AnnotationValue) (MutabilityWithMigration, bool) {
	n := JvmAnnotationNames()
	fq := annotationFq(a)
	var q MutabilityQualifier
	switch {
	case n.ReadOnlyAnnotations[fq]:
		q = ReadOnly
	case n.MutableAnnotations[fq]:
		q = Mutable
	default:
		return MutabilityWithMigration{}, false
	}
	l := r.state().ReportLevelForAnnotation(fq)
	if l == ReportIgnore {
		return MutabilityWithMigration{}, false
	}
	return MutabilityWithMigration{q, l == ReportWarn}, true
}

func (r qualifierResolver) extractMutability(as []sema.AnnotationValue) (MutabilityWithMigration, bool) {
	var found MutabilityWithMigration
	has := false
	for i := range as {
		e, ok := r.extractMutabilityOne(&as[i])
		var keep bool
		found, has, keep = mergeQualifier(found, has, e, ok, found == e, e.IsForWarningOnly, found.IsForWarningOnly)
		if !keep {
			return MutabilityWithMigration{}, false
		}
	}
	return found, has
}

// mergeQualifier is one step of extractQualifier: errors win over warnings; conflicting
// qualifiers of the same severity cancel out (keep false).
func mergeQualifier[T any](found T, has bool, e T, ok, equal, eWarn, fWarn bool) (T, bool, bool) {
	switch {
	case !has:
		return e, ok, true
	case !ok:
		return found, true, true
	case equal:
		return found, true, true
	case eWarn && !fWarn:
		return found, true, true
	case !eWarn && fWarn:
		return e, true, true
	}
	return found, false, false
}

func (r qualifierResolver) extractDefaultQualifiersOne(a *sema.AnnotationValue, isForWarningOnly bool) (DefaultQualifiers, bool) {
	if q, ok := r.resolveQualifierBuiltInDefaultAnnotation(a, isForWarningOnly); ok {
		return q, true
	}
	tq, applicability, ok := r.resolveTypeQualifierDefaultAnnotation(a)
	if !ok {
		return DefaultQualifiers{}, false
	}
	st, ok := r.resolveJsr305CustomState(a)
	if !ok {
		st = r.resolveJsr305AnnotationState(tq)
	}
	if st == ReportIgnore {
		return DefaultQualifiers{}, false
	}
	n, ok := r.extractNullabilityOne(tq, false)
	if !ok {
		return DefaultQualifiers{}, false
	}
	n.IsForWarningOnly = isForWarningOnly || st == ReportWarn
	return newDefaultQualifiers(n, applicability), true
}

// extractAndMergeDefaultQualifiers is extractAndMergeDefaultQualifiers (nil: none).
func (r qualifierResolver) extractAndMergeDefaultQualifiers(old *QualifiersByElementType, as []sema.AnnotationValue, isForWarningOnly bool) *QualifiersByElementType {
	if r.state().DisabledDefaultAnnotations() {
		return old
	}
	var extracted []DefaultQualifiers
	for i := range as {
		if q, ok := r.extractDefaultQualifiersOne(&as[i], isForWarningOnly); ok {
			extracted = append(extracted, q)
		}
	}
	if len(extracted) == 0 {
		return old
	}
	// considered[t]: seen; inconsistent[t]: conflicting.
	var slots [applicabilityCount]*DefaultQualifiers
	var considered, inconsistent [applicabilityCount]bool
	for i := range extracted {
		q := &extracted[i]
		for t := ApplicabilityType(0); t < applicabilityCount; t++ {
			if !q.QualifierApplicabilityTypes.Contains(t) {
				continue
			}
			switch {
			case !considered[t]:
				considered[t], slots[t] = true, q
			case inconsistent[t]:
			default:
				p, e := slots[t].NullabilityQualifier, q.NullabilityQualifier
				switch {
				case e == p || (e.IsForWarningOnly && !p.IsForWarningOnly):
				case !e.IsForWarningOnly && p.IsForWarningOnly:
					slots[t] = q
				default:
					inconsistent[t], slots[t] = true, nil
				}
			}
		}
	}
	byType := QualifiersByElementType{}
	if old != nil {
		byType = *old
	}
	updated := false
	for t := range slots {
		if slots[t] != nil {
			q := *slots[t]
			byType.DefaultQualifiers[t] = &q
			updated = true
		}
	}
	if !updated {
		return old
	}
	return &byType
}

// knownNullability is knownNullability.
func (r qualifierResolver) knownNullability(a *sema.AnnotationValue, forceWarning bool) (NullabilityWithMigration, bool) {
	n := JvmAnnotationNames()
	fq := annotationFq(a)
	l := r.state().ReportLevelForAnnotation(fq)
	if l == ReportIgnore {
		return NullabilityWithMigration{}, false
	}
	var q NullabilityQualifier
	switch {
	case n.NotNullAnnotations[fq]:
		q = NotNull
	case n.NullableAnnotations[fq]:
		q = Nullable
	case n.ForceFlexibilityAnnotations[fq]:
		q = ForceFlexibility
	case fq == n.JavaxNonnull:
		es := enumArguments(a)
		switch {
		case len(es) == 0 || es[0] == "ALWAYS":
			q = NotNull
		case es[0] == "MAYBE" || es[0] == "NEVER":
			q = Nullable
		case es[0] == "UNKNOWN":
			q = ForceFlexibility
		default:
			return NullabilityWithMigration{}, false
		}
	default:
		return NullabilityWithMigration{}, false
	}
	return NullabilityWithMigration{q, l == ReportWarn || forceWarning}, true
}
