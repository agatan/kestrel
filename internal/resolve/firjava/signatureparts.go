package firjava

// Port of AbstractSignatureParts.kt and EnhancementSignatureParts (SignatureEnhancement.kt)
// via crates/kestrel_resolve/src/java/enhancement/signature_parts.rs. Types enhanced for warnings
// (EnhancedTypeForWarningAttribute) are not type attributes here, so enhancedForWarnings of
// overridden types and bounds is not consulted beyond the top-level component.

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// TypeEnhancementInfo is TypeEnhancementInfo: predefined qualifiers by type component index.
type TypeEnhancementInfo map[int]TypeQualifiers

// copyForWarnings is copyForWarnings.
func (t TypeEnhancementInfo) copyForWarnings() TypeEnhancementInfo {
	out := make(TypeEnhancementInfo, len(t))
	for k, v := range t {
		v.IsNullabilityQualifierForWarning, v.IsMutabilityQualifierForWarning = true, true
		out[k] = v
	}
	return out
}

// indexedQualifiers is IndexedJavaTypeQualifiers.
type indexedQualifiers struct {
	computed   []TypeQualifiers
	predefined TypeEnhancementInfo
}

func (q *indexedQualifiers) get(index int) TypeQualifiers {
	if p, ok := q.predefined[index]; ok {
		return p
	}
	if index < len(q.computed) {
		return q.computed[index]
	}
	return TypeQualifiers{}
}

// typeAndDefaultQualifiers is TypeAndDefaultQualifiers (typ 0: a star projection).
type typeAndDefaultQualifiers struct {
	typ                      sema.TypeId
	defaultQualifiers        *QualifiersByElementType
	typeParameterForArgument sema.TypeParamId
}

// signatureParts is EnhancementSignatureParts.
type signatureParts struct {
	ctx      ts.Context
	resolver qualifierResolver
	// containerAnnotationsRaw is typeContainer?.annotations (unfiltered).
	containerAnnotationsRaw        []sema.AnnotationValue
	isCovariant                    bool
	forceOnlyHeadTypeConstructor   bool
	containerApplicabilityType     ApplicabilityType
	containerDefaultTypeQualifiers *QualifiersByElementType
	containerIsVarargParameter     bool
	// enhancedBounds are the bounds of the member's own type parameters after
	// enhanceTypeParameterBounds (which replaces them before the signature is enhanced).
	enhancedBounds map[sema.TypeParamId][]sema.TypeId
}

// typeAnnotations are the type-use annotations of a type (by class id).
func typeAnnotations(t sema.TypeId) []sema.AnnotationValue {
	ids := ts.Attributes(t).Annotations
	if len(ids) == 0 {
		return nil
	}
	out := make([]sema.AnnotationValue, len(ids))
	for i, c := range ids {
		out[i] = sema.AnnotationValue{ClassId: c}
	}
	return out
}

func (s *signatureParts) containerAnnotations() []sema.AnnotationValue {
	var out []sema.AnnotationValue
	for i := range s.containerAnnotationsRaw {
		// isAnnotationApplicableFromContainer = shouldPropagateNullability.
		if s.resolver.shouldPropagateNullability(&s.containerAnnotationsRaw[i]) {
			out = append(out, s.containerAnnotationsRaw[i])
		}
	}
	return out
}

// nullabilityQualifier is KotlinTypeMarker.nullabilityQualifier.
func nullabilityQualifierOf(t sema.TypeId) NullabilityQualifier {
	switch {
	case t.LowerBoundIfFlexible().IsMarkedNullable():
		return Nullable
	case !t.UpperBoundIfFlexible().IsMarkedNullable():
		return NotNull
	}
	return NullabilityNone
}

// mutabilityQualifierOf is KotlinTypeMarker.mutabilityQualifier.
func mutabilityQualifierOf(t sema.TypeId) MutabilityQualifier {
	m := JavaToKotlin()
	if l := t.LowerBoundIfFlexible(); l.Kind() == sema.KClass && m.IsReadOnly(l.ClassId().FqName()) {
		return ReadOnly
	}
	if u := t.UpperBoundIfFlexible(); u.Kind() == sema.KClass && m.IsMutable(u.ClassId().FqName()) {
		return Mutable
	}
	return MutabilityNone
}

// extractQualifiers of an overridden type component; forWarnings (0: none) is its
// enhancedForWarnings.
func (s *signatureParts) extractQualifiers(t, forWarnings sema.TypeId) TypeQualifiers {
	nErr := nullabilityQualifierOf(t)
	n := nErr
	if n == NullabilityNone && forWarnings != 0 {
		n = nullabilityQualifierOf(forWarnings)
	}
	mErr := mutabilityQualifierOf(t)
	m := mErr
	if m == MutabilityNone && forWarnings != 0 {
		m = mutabilityQualifierOf(forWarnings)
	}
	return TypeQualifiers{Nullability: n, Mutability: m, DefinitelyNotNull: s.ctx.IsDefinitelyNotNullType(t),
		IsNullabilityQualifierForWarning: n != nErr, IsMutabilityQualifierForWarning: m != mErr}
}

// typeParameterUse is typeConstructor().getTypeParameterClassifier().
func typeParameterUse(t sema.TypeId) sema.TypeParamId {
	l := t.LowerBoundIfFlexible()
	switch l.Kind() {
	case sema.KTypeParameter:
		return l.Data().Param
	case sema.KDefinitelyNotNull:
		if o := l.Data().Lower; o.Kind() == sema.KTypeParameter {
			return o.Data().Param
		}
	}
	return 0
}

func isArrayOrPrimitiveArrayType(t sema.TypeId) bool {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	c := l.ClassId()
	if c == ids.Array {
		return true
	}
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	return false
}

func (s *signatureParts) extractQualifiersFromAnnotations(t *typeAndDefaultQualifiers, def *DefaultQualifiers) TypeQualifiers {
	if t.typ == 0 && t.typeParameterForArgument != 0 && t.typeParameterForArgument.Variance() == sema.In {
		// ? cannot become ? extends X against C<in T>.
		return TypeQualifiers{}
	}
	isHead := t.typeParameterForArgument == 0
	var typeAnns []sema.AnnotationValue
	var tpUse sema.TypeParamId
	if t.typ != 0 {
		typeAnns = typeAnnotations(t.typ)
		tpUse = typeParameterUse(t.typ)
	}
	typeParameterBounds := s.containerApplicabilityType == ApplicabilityTypeParameterBounds
	var composed []sema.AnnotationValue
	switch {
	case !isHead:
		composed = typeAnns
	case !typeParameterBounds && t.typ != 0 && isArrayOrPrimitiveArrayType(t.typ):
		// enableImprovementsInStrictMode: TYPE_USE container annotations are not applied twice.
		for _, a := range s.containerAnnotations() {
			if !s.resolver.isTypeUseAnnotation(&a) {
				composed = append(composed, a)
			}
		}
		composed = append(composed, typeAnns...)
	default:
		composed = append(s.containerAnnotations(), typeAnns...)
	}
	mut, hasMut := s.resolver.extractMutability(composed)
	var mutQ MutabilityQualifier
	if hasMut {
		mutQ = mut.Qualifier
	}
	if n, ok := s.resolver.extractNullability(composed); ok {
		return TypeQualifiers{Nullability: n.Qualifier, Mutability: mutQ, DefinitelyNotNull: n.Qualifier == NotNull && tpUse != 0,
			IsNullabilityQualifierForWarning: n.IsForWarningOnly, IsMutabilityQualifierForWarning: hasMut && mut.IsForWarningOnly}
	}
	var refBounds NullabilityWithMigration
	hasRef := false
	if tpUse != 0 {
		refBounds, hasRef = s.boundsNullability(tpUse)
	}
	defN, hasDefN := getDefaultNullability(refBounds, hasRef, def)
	definitelyNotNull := (hasRef && refBounds.Qualifier == NotNull) || (tpUse != 0 && def != nil && def.DefinitelyNotNull)
	var subst NullabilityWithMigration
	hasSubst := false
	if t.typeParameterForArgument != 0 {
		subst, hasSubst = s.boundsNullability(t.typeParameterForArgument)
		if hasSubst && subst.Qualifier == Nullable {
			subst.Qualifier = ForceFlexibility
		}
	}
	r, hasR := mostSpecific(subst, hasSubst, defN, hasDefN)
	q := TypeQualifiers{Mutability: mutQ, DefinitelyNotNull: definitelyNotNull, IsMutabilityQualifierForWarning: hasMut && mut.IsForWarningOnly}
	if hasR {
		q.Nullability, q.IsNullabilityQualifierForWarning = r.Qualifier, r.IsForWarningOnly
	}
	return q
}

func (s *signatureParts) extractDefaultQualifier(t *typeAndDefaultQualifiers) *DefaultQualifiers {
	applicability := ApplicabilityTypeUse
	if t.typeParameterForArgument == 0 || s.containerApplicabilityType == ApplicabilityTypeParameterBounds {
		applicability = s.containerApplicabilityType
	}
	return t.defaultQualifiers.Get(applicability)
}

// boundsNullability is TypeParameterMarker.boundsNullability.
func (s *signatureParts) boundsNullability(p sema.TypeParamId) (NullabilityWithMigration, bool) {
	if !isJavaTypeParameter(p) {
		return NullabilityWithMigration{}, false
	}
	bounds := s.ctx.GetUpperBounds(p)
	if b, ok := s.enhancedBounds[p]; ok {
		bounds = b
	}
	allError := true
	for _, b := range bounds {
		if !b.IsError() {
			allError = false
		}
	}
	if allError {
		return NullabilityWithMigration{}, false
	}
	any, propagate := false, false
	for _, b := range bounds {
		if nullabilityQualifierOf(b) != NullabilityNone {
			any = true
			if s.shouldPropagateBoundNullness(b) {
				propagate = true
			}
		}
	}
	if !any {
		return NullabilityWithMigration{}, false
	}
	if !propagate {
		return NullabilityWithMigration{Qualifier: ForceFlexibility}, true
	}
	q := Nullable
	for _, b := range bounds {
		if !s.ctx.IsNullableType(b) {
			q = NotNull
			break
		}
	}
	return NullabilityWithMigration{Qualifier: q}, true
}

func (s *signatureParts) shouldPropagateBoundNullness(t sema.TypeId) bool {
	for _, a := range typeAnnotations(t) {
		if !s.resolver.shouldPropagateNullability(&a) {
			return false
		}
	}
	return true
}

// computeIndexedQualifiers is computeIndexedQualifiers; overridesForWarnings[k] (0: none) is
// the enhancedForWarnings of overrides[k].
func (s *signatureParts) computeIndexedQualifiers(t sema.TypeId, overrides, overridesForWarnings []sema.TypeId, predefined TypeEnhancementInfo,
	ignoreDeclarationNullabilityAnnotations bool) indexedQualifiers {
	indexedThis := s.toIndexed(t)
	fromSupertypes := make([][]typeAndDefaultQualifiers, len(overrides))
	for i, o := range overrides {
		fromSupertypes[i] = s.toIndexed(o)
	}
	covariantlyDifferent := false
	if s.isCovariant {
		for _, o := range overrides {
			if !ts.EqualTypesCtx(s.ctx, t, o, false, false) {
				covariantlyDifferent = true
				break
			}
		}
	}
	size := len(indexedThis)
	if s.forceOnlyHeadTypeConstructor {
		size = 1
	}
	computed := make([]TypeQualifiers, size)
	for index := range size {
		entry := &indexedThis[index]
		def := s.extractDefaultQualifier(entry)
		if index > 0 && covariantlyDifferent {
			if def != nil && def.PreferQualifierOverSupertype {
				computed[index] = s.extractQualifiersFromAnnotations(entry, def)
			}
			continue
		}
		q := s.extractQualifiersFromAnnotations(entry, def)
		var supers []TypeQualifiers
		for k, sup := range fromSupertypes {
			if index >= len(sup) || sup[index].typ == 0 {
				continue
			}
			var w sema.TypeId
			if index == 0 && k < len(overridesForWarnings) {
				w = overridesForWarnings[k]
			}
			supers = append(supers, s.extractQualifiers(sup[index].typ, w))
		}
		computed[index] = q.ComputeQualifiersForOverride(supers, index == 0 && s.isCovariant, index == 0 && s.containerIsVarargParameter,
			ignoreDeclarationNullabilityAnnotations)
	}
	return indexedQualifiers{computed: computed, predefined: predefined}
}

// toIndexed is toIndexed: a pre-order walk over the type and its arguments.
func (s *signatureParts) toIndexed(t sema.TypeId) []typeAndDefaultQualifiers {
	result := make([]typeAndDefaultQualifiers, 0, 1)
	root := typeAndDefaultQualifiers{typ: t,
		defaultQualifiers: s.resolver.extractAndMergeDefaultQualifiers(s.containerDefaultTypeQualifiers, typeAnnotations(t), false)}
	return s.flatten(root, result)
}

func (s *signatureParts) flatten(node typeAndDefaultQualifiers, result []typeAndDefaultQualifiers) []typeAndDefaultQualifiers {
	result = append(result, node)
	if node.typ == 0 {
		return result
	}
	lower := node.typ.LowerBoundIfFlexible()
	if lower.Kind() != sema.KClass {
		return result
	}
	params := s.ctx.Env.ClassTypeParameters(lower.ClassId())
	args := node.typ.TypeArguments()
	for i, p := range params {
		child := typeAndDefaultQualifiers{defaultQualifiers: node.defaultQualifiers, typeParameterForArgument: p}
		if i < len(args) {
			if a, ok := args[i].TypeOrNone(); ok {
				child.typ = a
				child.defaultQualifiers = s.resolver.extractAndMergeDefaultQualifiers(node.defaultQualifiers, typeAnnotations(a), false)
			}
		}
		result = s.flatten(child, result)
	}
	return result
}

// getDefaultNullability is getDefaultNullability.
func getDefaultNullability(ref NullabilityWithMigration, hasRef bool, def *DefaultQualifiers) (NullabilityWithMigration, bool) {
	if def != nil && def.PreferQualifierOverBound {
		return def.NullabilityQualifier, true
	}
	if hasRef && ref.Qualifier == NotNull {
		return ref, true
	}
	if def != nil {
		return def.NullabilityQualifier, true
	}
	return NullabilityWithMigration{}, false
}

// mostSpecific is mostSpecific.
func mostSpecific(a NullabilityWithMigration, hasA bool, b NullabilityWithMigration, hasB bool) (NullabilityWithMigration, bool) {
	switch {
	case !hasA || !hasB:
		if hasA {
			return a, true
		}
		return b, hasB
	case a.IsForWarningOnly && !b.IsForWarningOnly:
		return b, true
	case !a.IsForWarningOnly && b.IsForWarningOnly:
		return a, true
	case a.Qualifier < b.Qualifier:
		return b, true
	case a.Qualifier > b.Qualifier:
		return a, true
	}
	return b, true
}
