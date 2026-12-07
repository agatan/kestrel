package firjava

// Port of JavaTypeConversion.kt, MutableJavaTypeParameterStack.kt and the raw-type erasure of
// TypeUtils.kt (getProjectionsForRawType, eraseToUpperBound) via
// crates/kestrel_resolve/src/java/type_conversion.rs. Java types become flexible cone types: T!
// (T..T?), (Mutable)List<T!>! (MutableList<T!>..List<T!>?), raw types (C<Erased>..C<*>? with
// the RAW attribute), Array<(out) T!>! and primitives. Type-use annotations are kept in
// Attrs.Annotations (CustomAnnotationTypeAttribute), by class id.

import (
	"strings"

	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// conversionMode is FirJavaTypeConversionMode.
type conversionMode uint8

const (
	modeDefault conversionMode = iota
	modeAnnotationMember
	modeAnnotationConstructorParameter
	modeSupertype
	modeTypeParameterBoundFirstRound
	modeTypeParameterBoundAfterFirstRound
)

func (m conversionMode) insideAnnotation() bool {
	return m == modeAnnotationMember || m == modeAnnotationConstructorParameter
}

type stackEntry struct {
	ref   java.TypeParameterRef
	param sema.TypeParamId
}

// typeParameterStack is JavaTypeParameterStack: Java type parameter (owner + name) -> symbol. A
// member's stack is its own parameters on top of its class's stack (which includes the outer
// classes').
type typeParameterStack struct {
	own    []stackEntry
	parent *typeParameterStack
}

func (s *typeParameterStack) get(r java.TypeParameterRef) (sema.TypeParamId, bool) {
	for ; s != nil; s = s.parent {
		// Later entries win (addParameter overwrites), inner stacks shadow outer ones.
		for i := len(s.own) - 1; i >= 0; i-- {
			if s.own[i].ref == r {
				return s.own[i].param, true
			}
		}
	}
	return 0, false
}

// typeConverter converts the Java types of one declaration (toConeKotlinTypeProbablyFlexible).
type typeConverter struct {
	facade *Facade
	stack  *typeParameterStack
}

func (f *Facade) converter(stack *typeParameterStack) typeConverter { return typeConverter{f, stack} }

func (c typeConverter) ctx() ts.Context { return javaContext(c.facade.Session()) }

// toResolvedType is toFirResolvedTypeRef(...).coneType: SUPERTYPE mode takes the lower bound.
func (c typeConverter) toResolvedType(t *java.Type, mode conversionMode) sema.TypeId {
	r := c.toConeType(t, mode, nil)
	if mode == modeSupertype {
		return r.LowerBoundIfFlexible()
	}
	return r
}

// toConeType is JavaType?.toConeKotlinType: nil (an unknown type) is Any!.
func (c typeConverter) toConeType(t *java.Type, mode conversionMode, additional []java.Annotation) sema.TypeId {
	p := c.toProjection(t, sema.Invariant, mode, additional)
	if x, ok := p.TypeOrNone(); ok {
		return x
	}
	return anyFlexible()
}

// plainClassTypes memoizes the flexible types of Java class types without type arguments,
// annotations or rawness outside annotations: they depend on the class alone (the mapping to
// Kotlin classes is fixed), and member signatures repeat them over and over.
var plainClassTypes sema.DenseTable[sema.ClassId, sema.TypeId]

func (c typeConverter) plainClassType(ct *java.ClassifierType, mode conversionMode) sema.TypeId {
	id := ct.Classifier.Class
	if t := plainClassTypes.Get(id); t != nil {
		return *t
	}
	lower := c.forFlexibleBound(ct, mode, nil, 0)
	var t sema.TypeId
	if isTriviallyFlexible(ct.Classifier) {
		t = c.ctx().ToTrivialFlexibleType(lower)
	} else {
		t = ts.NewFlexible(lower, c.forFlexibleBound(ct, mode, nil, lower))
	}
	plainClassTypes.CompareAndSwap(id, nil, &t)
	return t
}

// toProjection is toConeTypeProjection.
func (c typeConverter) toProjection(t *java.Type, parameterVariance sema.Variance, mode conversionMode, additional []java.Annotation) sema.Projection {
	if t == nil {
		return sema.StarProjection
	}
	attrs := typeAnnotationAttrs(t.Annotations(), additional)
	switch t.Kind {
	case java.TypeClassifier:
		ct := t.Classifier
		if attrs == nil && !mode.insideAnnotation() && !ct.IsRaw && len(ct.TypeArguments) == 0 && ct.Classifier.Kind == java.ClassifierClass {
			return sema.InvariantOf(c.plainClassType(ct, mode))
		}
		lower := c.forFlexibleBound(ct, mode, attrs, 0)
		if mode.insideAnnotation() {
			return sema.InvariantOf(lower)
		}
		if !ct.IsRaw && isTriviallyFlexible(ct.Classifier) {
			return sema.InvariantOf(c.ctx().ToTrivialFlexibleType(lower))
		}
		upper := c.forFlexibleBound(ct, mode, attrs, lower)
		if ct.IsRaw {
			return sema.InvariantOf(ts.NewRaw(lower, upper))
		}
		return sema.InvariantOf(ts.NewFlexible(lower, upper))
	case java.TypeArray:
		return sema.InvariantOf(c.arrayType(t, mode, attrs))
	case java.TypePrimitive:
		id := sema.StandardClassIDs().Unit
		if t.Primitive != java.PrimVoid {
			id = primitiveClassId(t.Primitive)
		}
		return sema.InvariantOf(sema.ClassTypeWithAttrs(id, nil, false, attrs))
	}
	// Wildcard.
	argumentVariance := sema.In
	if t.IsExtends {
		argumentVariance = sema.Out
	}
	if t.Bound == nil {
		return sema.StarProjection
	}
	if parameterVariance != sema.Invariant && parameterVariance != argumentVariance {
		return sema.StarProjection
	}
	bound := c.toConeType(t.Bound, mode, extractNullabilityAnnotationOnBoundedWildcard(t.Annotations()))
	if t.IsExtends {
		return sema.OutOf(bound)
	}
	return sema.InOf(bound)
}

func (c typeConverter) arrayType(t *java.Type, mode conversionMode, attrs *sema.Attrs) sema.TypeId {
	ids := sema.StandardClassIDs()
	comp := t.Component
	var class sema.ClassId
	var inv, out []sema.Projection
	if comp.Kind == java.TypePrimitive && comp.Primitive != java.PrimVoid {
		class = ids.PrimitiveArrayTypeByElementType[primitiveClassId(comp.Primitive)]
	} else {
		class = ids.Array
		a := c.toConeType(comp, mode, nil)
		inv, out = []sema.Projection{sema.InvariantOf(a)}, []sema.Projection{sema.OutOf(a)}
	}
	switch mode {
	case modeAnnotationConstructorParameter:
		return sema.ClassTypeWithAttrs(class, out, false, attrs)
	case modeAnnotationMember:
		return sema.ClassTypeWithAttrs(class, inv, false, attrs)
	}
	return ts.NewFlexible(sema.ClassTypeWithAttrs(class, inv, false, attrs), sema.ClassTypeWithAttrs(class, out, true, attrs))
}

// forFlexibleBound is toConeKotlinTypeForFlexibleBound: the lower bound when lowerBound is 0,
// the upper bound otherwise.
func (c typeConverter) forFlexibleBound(ct *java.ClassifierType, mode conversionMode, attrs *sema.Attrs, lowerBound sema.TypeId) sema.TypeId {
	nullable := lowerBound != 0
	switch ct.Classifier.Kind {
	case java.ClassifierClass:
		javaID := ct.Classifier.Class
		m := JavaToKotlin()
		var mapped sema.ClassId
		var ok bool
		if mode.insideAnnotation() {
			mapped, ok = m.MapJavaToKotlinIncludingClassMapping(javaID.FqName())
		} else {
			mapped, ok = m.MapJavaToKotlin(javaID.FqName())
		}
		class := javaID
		if ok {
			class = mapped
		}
		if lowerBound == 0 || c.argumentsMakeSenseOnlyForMutableContainer(ct, class) {
			if r, ok := m.ReadOnlyToMutable(class); ok {
				class = r
			}
		}
		var lowerClass sema.ClassId
		if lowerBound != 0 && lowerBound.Kind() == sema.KClass {
			lowerClass = lowerBound.ClassId()
		}
		var args []sema.Projection
		switch {
		case ct.IsRaw:
			var params []sema.TypeParamId
			hasParams := false
			if lowerBound == 0 && mode != modeTypeParameterBoundFirstRound {
				if s, ok := c.regularClass(class); ok {
					params, hasParams = s.Data().TypeParameters, true
				}
			}
			if hasParams && !mode.insideAnnotation() {
				for _, t := range projectionsForRawType(c.ctx(), params, nil) {
					args = append(args, sema.InvariantOf(t))
				}
			} else {
				n := c.allTypeParametersNumber(javaID)
				for range n {
					args = append(args, sema.StarProjection)
				}
			}
		case lowerClass != class && len(ct.TypeArguments) > 0:
			args = c.buildTypeProjections(class, ct, mode)
		case lowerBound != 0:
			args = lowerBound.TypeArguments()
		}
		return sema.ClassTypeWithAttrs(class, args, nullable, attrs)
	case java.ClassifierTypeParameter:
		p, ok := c.stack.get(ct.Classifier.Param)
		if !ok {
			return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrUnresolvedType, Text: ct.Classifier.Param.Name.String()})
		}
		t := sema.TypeParameterType(p, nullable)
		if attrs != nil {
			t = t.WithAttrs(attrs)
		}
		return t
	}
	// ClassId.topLevel(FqName(classifierQualifiedName)).
	fq := ct.Classifier.Unresolved
	var class sema.ClassId
	if parent, ok := fq.Parent(); ok {
		class = sema.TopLevelClassId(parent, fq.ShortName())
	} else {
		class = sema.TopLevelClassId(sema.FqRoot, sema.NewName(fq.String()))
	}
	return sema.ClassTypeWithAttrs(class, nil, nullable, attrs)
}

func (c typeConverter) buildTypeProjections(class sema.ClassId, ct *java.ClassifierType, mode conversionMode) []sema.Projection {
	var params []sema.TypeParamId
	hasParams := false
	if mode != modeTypeParameterBoundFirstRound {
		if s, ok := c.regularClass(class); ok {
			params, hasParams = s.Data().TypeParameters, true
		}
	}
	// Truncated to the class's type parameter count for wrong-arity references in sources.
	count := len(ct.TypeArguments)
	if hasParams {
		count = min(count, len(params))
	}
	newMode := mode
	if mode.insideAnnotation() {
		newMode = modeDefault
	}
	out := make([]sema.Projection, count)
	for i := range count {
		v := sema.Invariant
		if hasParams && i < len(params) {
			v = params[i].Variance()
		}
		out[i] = c.toProjection(&ct.TypeArguments[i], v, newMode, nil)
	}
	return out
}

// argumentsMakeSenseOnlyForMutableContainer: List<in A> only makes sense as MutableList.
func (c typeConverter) argumentsMakeSenseOnlyForMutableContainer(ct *java.ClassifierType, class sema.ClassId) bool {
	m := JavaToKotlin()
	if !m.IsReadOnly(class.FqName()) {
		return false
	}
	mutable, ok := m.ReadOnlyToMutable(class)
	if !ok || len(ct.TypeArguments) == 0 || !ct.TypeArguments[len(ct.TypeArguments)-1].IsSuperWildcard() {
		return false
	}
	s, ok := c.regularClass(mutable)
	if !ok {
		return false
	}
	ps := s.Data().TypeParameters
	return len(ps) > 0 && ps[len(ps)-1].Variance() != sema.Out
}

// regularClass is toRegularClassSymbol(session).
func (c typeConverter) regularClass(id sema.ClassId) (sema.ClassSymbol, bool) {
	s, ok := c.facade.Session().ClassSymbol(id)
	if !ok || s.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	return s, true
}

// allTypeParametersNumber is JavaClass.allTypeParametersNumber(): own type parameters plus those
// of non-static outer classes, from the Java model (no symbol is loaded).
func (c typeConverter) allTypeParametersNumber(id sema.ClassId) int {
	result := 0
	for cur, ok := id, true; ok; {
		model := c.facade.ModelClass(cur)
		if model == nil {
			// A class that is not Java (a Kotlin class named by a Java source) is a JavaClass
			// upstream too, with the type parameters of the Kotlin class (its outer classes'
			// included for an inner class): raw C is C<X>..C<*>?.
			if s, ok := c.regularClass(cur); ok {
				result += len(s.Data().TypeParameters)
			}
			break
		}
		result += len(model.TypeParameters)
		if model.Modifiers.IsStatic {
			break
		}
		cur, ok = cur.Outer()
	}
	return result
}

// anyFlexible is Any! (ConeFlexibleType(Any, Any?, isTrivial = true)).
func anyFlexible() sema.TypeId {
	any := sema.StandardClassIDs().Any
	return ts.NewFlexible(sema.ClassType(any, nil, false), sema.ClassType(any, nil, true))
}

// isTriviallyFlexible is JavaClassifier.isTriviallyFlexible(): a class that is not one of the
// read-only collection interfaces, or a type parameter.
func isTriviallyFlexible(c java.Classifier) bool {
	switch c.Kind {
	case java.ClassifierClass:
		return !JavaToKotlin().IsReadOnlyAsJava(c.Class)
	case java.ClassifierTypeParameter:
		return true
	}
	return false
}

// primitiveClassId is StandardClassIds.byName(primitiveType.typeName).
func primitiveClassId(p java.PrimitiveType) sema.ClassId {
	ids := sema.StandardClassIDs()
	switch p {
	case java.PrimBoolean:
		return ids.Boolean
	case java.PrimChar:
		return ids.Char
	case java.PrimByte:
		return ids.Byte
	case java.PrimShort:
		return ids.Short
	case java.PrimInt:
		return ids.Int
	case java.PrimFloat:
		return ids.Float
	case java.PrimLong:
		return ids.Long
	}
	return ids.Double
}

// typeAnnotationAttrs is CustomAnnotationTypeAttribute of converted type-use annotations
// (resolved ones only); nil when none.
func typeAnnotationAttrs(lists ...[]java.Annotation) *sema.Attrs {
	var a *sema.Attrs
	for _, l := range lists {
		for i := range l {
			if l[i].ClassId == 0 {
				continue
			}
			if a == nil {
				a = &sema.Attrs{}
			}
			a.Annotations = append(a.Annotations, mappedAnnotationClassId(l[i].ClassId))
		}
	}
	return a
}

// extractNullabilityAnnotationOnBoundedWildcard: RxJava 3 annotations only (KT-53041).
func extractNullabilityAnnotationOnBoundedWildcard(as []java.Annotation) []java.Annotation {
	for i := range as {
		if as[i].ClassId == 0 {
			continue
		}
		s := as[i].ClassId.FqName().String()
		if s == "io.reactivex.rxjava3.annotations.Nullable" || s == "io.reactivex.rxjava3.annotations.NonNull" {
			return as[i : i+1]
		}
	}
	return nil
}

// ----------------------------------------------------------------------------- raw types

// projectionsForRawType is getProjectionsForRawType(session, nullabilities): the erasures,
// nullable where nullable(index) (nil: none).
func projectionsForRawType(ctx ts.Context, params []sema.TypeParamId, nullable func(int) bool) []sema.TypeId {
	cache := map[sema.TypeParamId]sema.TypeId{}
	out := make([]sema.TypeId, len(params))
	for i, p := range params {
		e := eraseToUpperBound(ctx, p, cache)
		if nullable != nil && nullable(i) {
			e = ctx.WithNullability(e, true)
		}
		out[i] = e
	}
	return out
}

const recursionMarkerPrefix = "RecursiveTypeParameterDuringErasure:"

// eraseToUpperBound is FirTypeParameter.eraseToUpperBound(mode = FOR_RAW_TYPE_ERASURE); cache
// holds 0 while an erasure is in progress (ConeRecursiveTypeParameterDuringErasureError).
func eraseToUpperBound(ctx ts.Context, p sema.TypeParamId, cache map[sema.TypeParamId]sema.TypeId) sema.TypeId {
	if t, ok := cache[p]; ok {
		if t == 0 {
			return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: recursionMarkerPrefix + p.Name().String()})
		}
		return t
	}
	cache[p] = 0
	// bounds.first(): unresolved (not yet converted) Java bounds erase to Any.
	result := sema.ClassType(sema.StandardClassIDs().Any, nil, false)
	if bs := typeParameterBoundsForErasure(p); len(bs) > 0 {
		result = eraseAsUpperBound(ctx, bs[0], cache)
	}
	cache[p] = result
	return result
}

func isRecursionMarker(t sema.TypeId) bool {
	if t.Kind() != sema.KError {
		return false
	}
	k := t.Data().Error()
	return k.Tag == sema.ErrOther && strings.HasPrefix(k.Text, recursionMarkerPrefix)
}

// eraseAsUpperBound is ConeKotlinType.eraseAsUpperBound.
func eraseAsUpperBound(ctx ts.Context, t sema.TypeId, cache map[sema.TypeParamId]sema.TypeId) sema.TypeId {
	d := t.Data()
	switch d.Kind {
	case sema.KClass, sema.KError:
		return eraseArgumentsDeeply(ctx, t, cache)
	case sema.KFlexible:
		return ctx.ConeFlexibleOrSimpleType(eraseAsUpperBound(ctx, d.Lower, cache), eraseAsUpperBound(ctx, d.Upper, cache), false)
	case sema.KTypeParameter:
		e := eraseToUpperBound(ctx, d.Param, cache)
		if d.Nullable {
			return ctx.WithNullability(e, true)
		}
		return e
	case sema.KDefinitelyNotNull:
		return ctx.MakeConeTypeDefinitelyNotNullOrNotNull(eraseAsUpperBound(ctx, d.Lower, cache), false, false)
	}
	panic("firjava: unexpected Java type parameter upper bound: " + sema.RenderType(t))
}

// eraseArgumentsDeeply is replaceArgumentsDeeply with the raw-erasure replacement.
func eraseArgumentsDeeply(ctx ts.Context, t sema.TypeId, cache map[sema.TypeParamId]sema.TypeId) sema.TypeId {
	args := t.TypeArguments()
	if len(args) == 0 {
		return t
	}
	out := make([]sema.Projection, len(args))
	for i, a := range args {
		ty, ok := a.TypeOrNone()
		if !ok {
			out[i] = a
			continue
		}
		deep := a
		if len(ty.TypeArguments()) > 0 {
			deep = ts.ReplaceProjectionType(a, replaceDeeply(ctx, ty, cache))
		}
		ty, ok = deep.TypeOrNone()
		if !ok {
			out[i] = deep
			continue
		}
		l := ty.LowerBoundIfFlexible()
		if l.Kind() != sema.KTypeParameter {
			out[i] = deep
			continue
		}
		e := eraseToUpperBound(ctx, l.Data().Param, cache)
		if isRecursionMarker(e) {
			out[i] = sema.StarProjection
		} else {
			out[i] = sema.InvariantOf(e)
		}
	}
	return ts.WithArguments(t, out)
}

// replaceDeeply is KotlinTypeMarker.replaceArgumentsDeeply for an argument type.
func replaceDeeply(ctx ts.Context, t sema.TypeId, cache map[sema.TypeParamId]sema.TypeId) sema.TypeId {
	if l, u, ok := ts.FlexibleBounds(t); ok {
		return ctx.ConeFlexibleOrSimpleType(eraseArgumentsDeeply(ctx, l, cache), eraseArgumentsDeeply(ctx, u, cache), false)
	}
	return eraseArgumentsDeeply(ctx, t, cache)
}
