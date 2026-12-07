package resolver

// kotlinx.serialization: the K2 frontend declaration generation. Port of
// crates/kestrel_resolve/src/plugins/serialization.rs (kotlinc 2.4.21's
// SerializationFirResolveExtension, FirSerializationPredicates, SerializationFirUtils,
// NamingConventions, DependencySerializationInfoProvider; Kotlin project, Apache License 2.0);
// JVM platform only.
//
// Generated: a `Companion` object (private constructor) for classes that should have generated
// methods in the companion and have none; `serializer(typeSerial0: KSerializer<T0>, ...):
// KSerializer<C<T0, ...>>` (and the internal `generatedSerializer` with
// @KeepGeneratedSerializer) in the companion of a serializable class and in serializable
// objects; the `$serializer` nested object (a class with the type parameters of a generic
// class), @Deprecated(HIDDEN), implementing GeneratedSerializer<C<...>>, with copies of
// serialize, deserialize, childSerializers, typeParametersSerializers, the descriptor property
// and its constructors. Not emulated (as in the Rust port): external serializers
// (@Serializer(forClass = ...)) and local serializable classes.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

var (
	serializationPackage         = sema.ParseFqName("kotlinx.serialization")
	serializationInternalPackage = sema.ParseFqName("kotlinx.serialization.internal")
	serializableId               = sema.TopLevelClassId(serializationPackage, sema.NewName("Serializable"))
	serializerAnnotationId       = sema.TopLevelClassId(serializationPackage, sema.NewName("Serializer"))
	keepGeneratedSerializerId    = sema.TopLevelClassId(serializationPackage, sema.NewName("KeepGeneratedSerializer"))
	metaSerializableId           = sema.TopLevelClassId(serializationPackage, sema.NewName("MetaSerializable"))
	kserializerId                = sema.TopLevelClassId(serializationPackage, sema.NewName("KSerializer"))
	generatedSerializerId        = sema.TopLevelClassId(serializationInternalPackage, sema.NewName("GeneratedSerializer"))

	serializerClassName             = sema.NewName("$serializer")
	serializerProviderName          = sema.NewName("serializer")
	generatedSerializerProviderName = sema.NewName("generatedSerializer")
	saveName                        = sema.NewName("serialize")
	loadName                        = sema.NewName("deserialize")
	serialDescFieldName             = sema.NewName("descriptor")
	childSerializersGetterName      = sema.NewName("childSerializers")
	typeParamsSerializersGetterName = sema.NewName("typeParametersSerializers")
	enumSerializerFactoryName       = sema.NewName("createSimpleEnumSerializer")
	annotatedEnumSerializerName     = sema.NewName("createAnnotatedEnumSerializer")
)

const (
	typeArgPrefix           = "typeSerial"
	deprecatedHiddenMessage = "This synthesized declaration should not be used directly"
)

// FirSerializationPredicates.
var (
	predSerializerFor                   = annotatedPredicate([]sema.FqName{serializerAnnotationId.FqName()})
	predHasMetaAnnotation               = metaAnnotatedPredicate([]sema.FqName{metaSerializableId.FqName()}, false)
	predAnnotatedWithSerializableOrMeta = annotatedPredicate([]sema.FqName{serializableId.FqName()}).or(predHasMetaAnnotation)
	predAnnotatedWithKeepSerializer     = annotatedPredicate([]sema.FqName{keepGeneratedSerializerId.FqName()})
)

// serializationQueries are the SerializationFirUtils queries on class symbols, for one
// use-site session.
type serializationQueries struct {
	r       *Resolver
	session sema.SessionId
}

func (q serializationQueries) kind(s sema.ClassSymbol) (sema.ClassKind, bool) {
	return q.r.ClassKind(s)
}

func (q serializationQueries) isKind(s sema.ClassSymbol, k sema.ClassKind) bool {
	got, ok := q.kind(s)
	return ok && got == k
}

func (q serializationQueries) serializableAnnotation(s sema.ClassSymbol) (CompilerRequiredAnnotation, bool) {
	return q.r.compilerRequiredAnnotation(s, serializableId)
}

func (q serializationQueries) hasSerializableAnnotation(s sema.ClassSymbol) bool {
	_, ok := q.serializableAnnotation(s)
	return ok
}

func (q serializationQueries) hasMetaSerializableAnnotation(s sema.ClassSymbol) bool {
	return q.r.predicateMatches(q.session, predHasMetaAnnotation, s)
}

func (q serializationQueries) hasSerializableOrMetaAnnotation(s sema.ClassSymbol) bool {
	return q.hasSerializableAnnotation(s) || q.hasMetaSerializableAnnotation(s)
}

func (q serializationQueries) hasSerializableOrMetaAnnotationWithoutArgs(s sema.ClassSymbol) bool {
	if a, ok := q.serializableAnnotation(s); ok {
		return !a.HasArguments
	}
	return q.hasMetaSerializableAnnotation(s)
}

func (q serializationQueries) isInternallySerializableObject(s sema.ClassSymbol) bool {
	return q.isKind(s, sema.KindObject) && q.hasSerializableOrMetaAnnotationWithoutArgs(s)
}

func (q serializationQueries) isSerializableObject(s sema.ClassSymbol) bool {
	return q.isKind(s, sema.KindObject) && q.hasSerializableOrMetaAnnotation(s)
}

func (q serializationQueries) isSealedSerializableInterface(s sema.ClassSymbol) bool {
	m, has := q.r.rawModalityOf(s)
	return q.isKind(s, sema.KindInterface) && has && m == sema.Sealed && q.hasSerializableOrMetaAnnotation(s)
}

func (q serializationQueries) isSerializableInterfaceWithCustom(s sema.ClassSymbol) bool {
	a, ok := q.serializableAnnotation(s)
	return q.isKind(s, sema.KindInterface) && ok && a.HasArguments
}

func (q serializationQueries) isSerializableEnum(s sema.ClassSymbol) bool {
	return q.isKind(s, sema.KindEnumClass) && q.hasSerializableOrMetaAnnotation(s)
}

func (q serializationQueries) shouldHaveGeneratedMethodsInCompanion(s sema.ClassSymbol) bool {
	return q.isSerializableObject(s) || q.isSerializableEnum(s) || (q.isKind(s, sema.KindClass) && q.hasSerializableOrMetaAnnotation(s)) ||
		q.isSealedSerializableInterface(s) || q.isSerializableInterfaceWithCustom(s)
}

func (q serializationQueries) isInternalSerializable(s sema.ClassSymbol) bool {
	return q.isKind(s, sema.KindClass) && q.hasSerializableOrMetaAnnotationWithoutArgs(s)
}

func (q serializationQueries) keepGeneratedSerializer(s sema.ClassSymbol) bool {
	_, ok := q.r.compilerRequiredAnnotation(s, keepGeneratedSerializerId)
	return ok
}

func (q serializationQueries) isFinalOrOpen(s sema.ClassSymbol) bool {
	m, has := q.r.rawModalityOf(s)
	return !has || m == sema.Final || m == sema.Open
}

func (q serializationQueries) shouldHaveGeneratedSerializer(s sema.ClassSymbol, useGeneratedEnumSerializer bool) bool {
	k, _ := q.kind(s)
	return (q.isInternalSerializable(s) && q.isFinalOrOpen(s)) ||
		(q.isKind(s, sema.KindEnumClass) && useGeneratedEnumSerializer && q.hasSerializableOrMetaAnnotationWithoutArgs(s)) ||
		(q.keepGeneratedSerializer(s) && k != sema.KindEnumClass && k != sema.KindObject)
}

func (q serializationQueries) isExternalSerializer(s sema.ClassSymbol) bool {
	return q.r.predicateMatches(q.session, predSerializerFor, s)
}

// serializationExtension is SerializationFirResolveExtension.
type serializationExtension struct {
	enumOnce                   sync.Once
	useGeneratedEnumSerializer bool
}

func (e *serializationExtension) predicates() []*DeclarationPredicate {
	// predSerializerFor is registered by SerializationFirSupertypesExtension upstream.
	return []*DeclarationPredicate{predAnnotatedWithSerializableOrMeta, predHasMetaAnnotation, predAnnotatedWithKeepSerializer, predSerializerFor}
}

// usesGeneratedEnumSerializer is DependencySerializationInfoProvider.useGeneratedEnumSerializer:
// the runtime lacks the enum serializer factories, so enums get a generated $serializer.
func (e *serializationExtension) usesGeneratedEnumSerializer(r *Resolver, session sema.SessionId) bool {
	e.enumOnce.Do(func() {
		has := func(name sema.Name) bool {
			for _, c := range r.TopLevelCallables(nil, session, serializationInternalPackage, name) {
				if c.Kind() == sema.CallableFunction {
					return true
				}
			}
			return false
		}
		e.useGeneratedEnumSerializer = !has(enumSerializerFactoryName) || !has(annotatedEnumSerializerName)
	})
	return e.useGeneratedEnumSerializer
}

func ownTypeParameters(class sema.ClassSymbol) []sema.TypeParamId {
	var out []sema.TypeParamId
	for _, p := range class.Data().TypeParameters {
		if IsOwnTypeParameter(p, class) {
			out = append(out, p)
		}
	}
	return out
}

func paramNames(params []sema.TypeParamId) []sema.Name {
	out := make([]sema.Name, len(params))
	for i, p := range params {
		out[i] = p.Name()
	}
	return out
}

func typeSerialParameters(params []sema.TypeParamId) []namedType {
	out := make([]namedType, len(params))
	for i, p := range params {
		out[i] = namedType{sema.NewName(fmt.Sprintf("%s%d", typeArgPrefix, i)), classTypeOf(kserializerId, sema.TypeParameterType(p, false))}
	}
	return out
}

// supertypeMember is a member found in a supertype's scope, with its signature substituted.
type supertypeMember struct {
	symbol     sema.CallableSymbol
	signature  *sema.Signature
	returnType sema.TypeId
}

// membersOfSupertype are the members named name of the use-site scope of supertype: the
// hierarchy is walked breadth-first with the substitution of the type arguments, and the
// members of the nearest level that declares the name are the results (sufficient for the
// KSerializer hierarchy the generated serializers implement).
func (r *Resolver) membersOfSupertype(session sema.SessionId, supertype sema.TypeId, name sema.Name, function bool) []supertypeMember {
	ctx := ts.NewContext(r.Env(session))
	level := []sema.TypeId{supertype}
	var visited []sema.ClassId
	for len(level) > 0 {
		var found []supertypeMember
		var next []sema.TypeId
		for _, t := range level {
			if t.Kind() != sema.KClass {
				continue
			}
			class := t.ClassId()
			seen := false
			for _, v := range visited {
				seen = seen || v == class
			}
			if seen {
				continue
			}
			visited = append(visited, class)
			sym, ok := r.ClassLike(session, class)
			if !ok {
				continue
			}
			firjava.EnsureMembers(sym)
			var subst []ts.ParamSubstitution
			args := t.TypeArguments()
			for i, p := range sym.Data().TypeParameters {
				a := ts.Standard().NullableAny
				if i < len(args) {
					if x, ok := args[i].TypeOrNone(); ok {
						a = x
					}
				}
				subst = append(subst, ts.ParamSubstitution{Param: p, Type: a})
			}
			sub := ts.CreateSubstitutorByMap(subst, false)
			apply := func(x sema.TypeId) sema.TypeId {
				if sub == nil || x == 0 {
					return x
				}
				return sub.SubstituteOrSelf(ctx, x)
			}
			if members, ok := sym.Data().Members.Get(); ok {
				for _, m := range members.Callables[name] {
					isFunction, isProperty := m.Kind() == sema.CallableFunction, m.Kind() == sema.CallableProperty
					if (function && !isFunction) || (!function && !isProperty) {
						continue
					}
					d := m.Data()
					sig, _ := d.Signature.Get()
					if sig == nil {
						sig = &sema.Signature{}
					}
					mapParams := func(ps []sema.ValueParam) []sema.ValueParam {
						out := make([]sema.ValueParam, len(ps))
						for i, p := range ps {
							p.Type, p.VarargElement = apply(p.Type), apply(p.VarargElement)
							out[i] = p
						}
						return out
					}
					rt, ok := d.ReturnType.Get()
					if !ok {
						panic(fmt.Sprintf("resolver: return type of %v", d.Id))
					}
					found = append(found, supertypeMember{m, &sema.Signature{Receiver: apply(sig.Receiver), ContextParameters: mapParams(sig.ContextParameters), ValueParameters: mapParams(sig.ValueParameters)}, apply(rt)})
				}
			}
			for _, st := range r.Supertypes(sym) {
				next = append(next, apply(st))
			}
		}
		if len(found) > 0 {
			return found
		}
		level = next
	}
	return nil
}

// fromSupertype is getFromSupertype(callableId, owner): the single member of that name.
func (r *Resolver) fromSupertype(session sema.SessionId, owner sema.ClassSymbol, name sema.Name, function bool) (supertypeMember, bool) {
	supertypes, ok := owner.Data().Supertypes.Get()
	if !ok {
		panic(fmt.Sprintf("resolver: supertypes of generated class %v", owner.ClassId()))
	}
	var targets []supertypeMember
	for _, t := range supertypes {
		targets = append(targets, r.membersOfSupertype(session, t, name, function)...)
	}
	if len(targets) != 1 {
		return supertypeMember{}, false
	}
	return targets[0], true
}

func (e *serializationExtension) nestedClassifiersNames(r *Resolver, session sema.SessionId, class sema.ClassSymbol) []sema.Name {
	if class.Data().Origin.IsJava() {
		return nil
	}
	q := serializationQueries{r, session}
	var out []sema.Name
	if q.shouldHaveGeneratedMethodsInCompanion(class) && !q.isSerializableObject(class) {
		out = append(out, sema.KnownDefaultNameForCompanionObject)
	}
	if q.shouldHaveGeneratedSerializer(class, e.usesGeneratedEnumSerializer(r, session)) && !q.isInternallySerializableObject(class) {
		out = append(out, serializerClassName)
	}
	return out
}

func (e *serializationExtension) generateNestedClassLikeDeclaration(r *Resolver, session sema.SessionId, owner sema.ClassSymbol, name sema.Name) (sema.ClassSymbol, bool) {
	if !r.predicateMatches(session, predAnnotatedWithSerializableOrMeta, owner) {
		return 0, false
	}
	switch name {
	case sema.KnownDefaultNameForCompanionObject:
		// generateCompanionDeclaration (no SerializerFactory supertype on the JVM).
		if owner.Data().CompanionName() != 0 {
			return 0, false
		}
		return r.createNestedClass(session, owner, pluginKeySerialization, classSpec{name: name, kind: sema.KindObject, visibility: sema.Public,
			modality: sema.Final, flags: sema.StatusCompanion}, func([]sema.TypeParamId) []sema.TypeId { return nil }), true
	case serializerClassName:
		// generateSerializerImplClass.
		params := ownTypeParameters(owner)
		kind := sema.KindClass
		if len(params) == 0 {
			kind = sema.KindObject
		}
		ownerId := owner.ClassId()
		return r.createNestedClass(session, owner, pluginKeySerialization, classSpec{name: name, kind: kind, visibility: sema.Public, modality: sema.Final,
			typeParameters: paramNames(params), annotations: []sema.AnnotationValue{deprecatedHidden(deprecatedHiddenMessage)}},
			func(tps []sema.TypeParamId) []sema.TypeId {
				return []sema.TypeId{classTypeOf(generatedSerializerId, classTypeOf(ownerId, typeParameterTypes(tps)...))}
			}), true
	}
	panic(fmt.Sprintf("resolver: Can't generate class %v", owner.ClassId().Nested(name)))
}

func (e *serializationExtension) callableNamesForClass(r *Resolver, session sema.SessionId, class sema.ClassSymbol) []sema.Name {
	q := serializationQueries{r, session}
	external := q.isExternalSerializer(class)
	var out []sema.Name
	switch {
	case r.IsCompanion(class) && !external:
		out = append(out, serializerProviderName)
		if c, ok := r.ContainingClass(session, class); ok && q.keepGeneratedSerializer(c) {
			out = append(out, generatedSerializerProviderName)
		}
		if o := class.Data().Origin; o.Kind == sema.OriginPlugin && o.Plugin == pluginKeySerialization {
			out = append(out, sema.KnownInit)
		}
	case class.ClassId().ShortName() == serializerClassName:
		out = append(out, sema.KnownInit, saveName, loadName, serialDescFieldName)
		supertypes, _ := class.Data().Supertypes.Get()
		for _, t := range supertypes {
			if t.Kind() == sema.KClass && t.ClassId() == generatedSerializerId {
				out = append(out, childSerializersGetterName)
				if len(class.Data().TypeParameters) > 0 {
					out = append(out, typeParamsSerializersGetterName)
				}
				break
			}
		}
	case external:
		// External serializers are not emulated.
	case q.isSerializableObject(class):
		out = append(out, serializerProviderName)
		if q.keepGeneratedSerializer(class) {
			out = append(out, generatedSerializerProviderName)
		}
	}
	return out
}

func (e *serializationExtension) generateFunctions(r *Resolver, session sema.SessionId, owner sema.ClassSymbol, name sema.Name) []sema.CallableSymbol {
	q := serializationQueries{r, session}
	if name == serializerProviderName || name == generatedSerializerProviderName {
		var serializable sema.ClassSymbol
		switch {
		case q.isSerializableObject(owner):
			// Using self has priority over the outer class.
			serializable = owner
		case r.IsCompanion(owner):
			c, ok := r.ContainingClass(session, owner)
			if !ok || !q.shouldHaveGeneratedMethodsInCompanion(c) {
				return nil
			}
			serializable = c
		default:
			return nil
		}
		// generateSerializerGetterInCompanion (serializableGetterFromFactory needs
		// companionNeedsSerializerFactory, false on the JVM).
		visibility := sema.Internal
		if name == serializerProviderName {
			visibility = sema.Public
		}
		serializableId := serializable.ClassId()
		return []sema.CallableSymbol{r.createMemberFunction(session, owner, pluginKeySerialization, functionSpec{
			name: name, visibility: visibility, modality: sema.Final, typeParameters: paramNames(ownTypeParameters(serializable)),
			valueParameters: typeSerialParameters,
			returnType: func(tps []sema.TypeParamId) sema.TypeId {
				return classTypeOf(kserializerId, classTypeOf(serializableId, typeParameterTypes(tps)...))
			},
		})}
	}
	if owner.ClassId().ShortName() != serializerClassName {
		return nil
	}
	if name != saveName && name != loadName && name != childSerializersGetterName && name != typeParamsSerializersGetterName {
		return nil
	}
	target, ok := r.fromSupertype(session, owner, name, true)
	if !ok {
		return nil
	}
	return []sema.CallableSymbol{r.copyFunction(session, target.symbol, owner, pluginKeySerialization, target.signature, target.returnType, func(st sema.Status) sema.Status {
		st.Modality = sema.Final
		return st
	})}
}

func (e *serializationExtension) generateProperties(r *Resolver, session sema.SessionId, owner sema.ClassSymbol, name sema.Name) []sema.CallableSymbol {
	if owner.ClassId().ShortName() != serializerClassName || name != serialDescFieldName {
		return nil
	}
	target, ok := r.fromSupertype(session, owner, name, false)
	if !ok {
		return nil
	}
	return []sema.CallableSymbol{r.createMemberProperty(session, owner, pluginKeySerialization, name, target.returnType)}
}

func (e *serializationExtension) generateConstructors(r *Resolver, session sema.SessionId, owner sema.ClassSymbol) []sema.CallableSymbol {
	// createDefaultPrivateConstructor.
	out := []sema.CallableSymbol{r.createConstructor(session, owner, pluginKeySerialization, sema.Private, nil)}
	if params := ownTypeParameters(owner); owner.ClassId().ShortName() == serializerClassName && len(params) > 0 {
		out = append(out, r.createConstructor(session, owner, pluginKeySerialization, sema.Public, typeSerialParameters(params)))
	}
	return out
}
