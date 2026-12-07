package library

// Port of deserializeClassToSymbol and its helpers (ClassDeserialization.kt),
// FirJvmDeserializationExtension.configureDeserializedClass and the enum member generators of
// EnumClassUtils.kt via crates/kestrel_resolve/src/library/class.rs. Nested classes are
// deserialized before the outer symbol is allocated, so the symbol is complete (companion
// included) when it is published.

import (
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// nestedLoader loads nested classifiers while their outer class is deserialized
// (deserializeNestedClass / registration of nested type aliases).
type nestedLoader interface {
	// nestedClass is deserializeNestedClass(classId, context); ok false when there is no such
	// Kotlin class.
	nestedClass(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error)
	// registerNestedTypeAlias records a nested type alias deserialized with its outer class.
	registerNestedTypeAlias(id sema.ClassId, s sema.ClassSymbol)
}

// classSource are the inputs of deserializeClassToSymbol that vary between class files and
// built-ins.
type classSource struct {
	classID     sema.ClassId
	proto       *proto.Class
	names       *names
	annotations annotationDeserializer
	// consts is platformConstDeserializer (FirJvmConstDeserializer of this class file) or the
	// protocol deserializer for built-ins (isPlatformConst false).
	consts          constDeserializer
	isPlatformConst bool
	flexible        flexibleTypeFactory
	container       *ContainerSource
	// maybeFullValueClass is FirDeserializationExtension.isMaybeFullValueClass(containerSource).
	maybeFullValueClass bool
}

func classKindOf(k proto.ClassKind, ok bool) sema.ClassKind {
	if !ok {
		return sema.KindClass
	}
	switch k {
	case proto.ClassKindInterface:
		return sema.KindInterface
	case proto.ClassKindEnumClass:
		return sema.KindEnumClass
	case proto.ClassKindEnumEntry:
		return sema.KindEnumEntry
	case proto.ClassKindAnnotationClass:
		return sema.KindAnnotationClass
	case proto.ClassKindObject, proto.ClassKindCompanionObject:
		return sema.KindObject
	}
	return sema.KindClass
}

var arrayClasses = map[string]bool{"Array": true, "ByteArray": true, "CharArray": true, "ShortArray": true, "IntArray": true,
	"LongArray": true, "FloatArray": true, "DoubleArray": true, "BooleanArray": true}

type membersBuilder struct {
	members sema.ClassMembers
}

func (m *membersBuilder) addCallable(s sema.CallableSymbol) {
	if m.members.Callables == nil {
		m.members.Callables = map[sema.Name][]sema.CallableSymbol{}
	}
	n := s.Name()
	m.members.Callables[n] = append(m.members.Callables[n], s)
}

func (m *membersBuilder) addClassifier(n sema.Name, id sema.ClassId) {
	if m.members.Classifiers == nil {
		m.members.Classifiers = map[sema.Name]sema.ClassId{}
	}
	m.members.Classifiers[n] = id
}

// deserializeClass is deserializeClassToSymbol.
func deserializeClass(e *env, src *classSource, parent *context, nested nestedLoader) (sema.ClassSymbol, error) {
	id := src.classID
	cp := src.proto
	flags := cp.FlagsOrDefault()
	kind, kindOK := metadata.ClassKindOf(flags)
	classModality := flagModality(flags)
	classVisibility := flagVisibility(flags)
	isCompanion := kindOK && kind == proto.ClassKindCompanionObject
	isInner := metadata.IsInner.Get(flags)
	isValue := metadata.IsValueClass.Get(flags)
	isInline := isValue && (!src.maybeFullValueClass || cp.InlineClassUnderlyingPropertyName.Set)
	isExpect := metadata.IsExpectClass.Get(flags)
	classStatus := status(classVisibility, classModality,
		flag(isExpect, sema.StatusExpect)|
			flag(isCompanion, sema.StatusCompanion)|
			flag(isInner, sema.StatusInner)|
			flag(metadata.IsData.Get(flags), sema.StatusData)|
			flag(isValue, sema.StatusValueClass)|
			flag(isInline, sema.StatusInline)|
			flag(metadata.IsExternalClass.Get(flags), sema.StatusExternal)|
			flag(metadata.IsFunInterface.Get(flags), sema.StatusFunInterface)|
			flag(metadata.HasEnumEntries.Get(flags), sema.StatusHasEnumEntries))
	table := metadata.NewTypeTable(cp.TypeTable)
	relative := id.Relative()
	var ctx *context
	var err error
	if parent != nil {
		consts := src.consts
		if isCompanion || !src.isPlatformConst {
			consts = parent.consts
		}
		ctx, err = parent.child(cp.TypeParameter, src.names, table, relative, true, src.annotations, consts, isInner)
	} else {
		ctx, err = rootContext(e, src.names, table, src.annotations, src.flexible, src.consts, id.Package(), relative, true, cp.TypeParameter)
	}
	if err != nil {
		return 0, err
	}
	ownTypeParameters := ctx.types.ownTypeParameters()
	typeParameters := ownTypeParameters
	if isInner && parent != nil {
		typeParameters = append(append([]sema.TypeParamId(nil), ownTypeParameters...), parent.allTypeParameters()...)
	}

	supertypeProtos, err := table.ClassSupertypes(nil, cp)
	if err != nil {
		return 0, err
	}
	supertypes := make([]sema.TypeId, 0, len(supertypeProtos)+2)
	for _, t := range supertypeProtos {
		st, err := ctx.types.typ(t)
		if err != nil {
			return 0, err
		}
		supertypes = append(supertypes, st)
	}

	info := &classInfo{proto: cp, classID: id, typeParameters: typeParameters, ownTypeParameters: ownTypeParameters,
		isInner: isInner, isAnnotationClass: kindOK && kind == proto.ClassKindAnnotationClass}
	var mb membersBuilder
	for i := range cp.Function {
		s, err := ctx.loadFunction(&cp.Function[i], cp, nil)
		if err != nil {
			return 0, err
		}
		mb.addCallable(s)
	}
	// propertiesInOrder: the serialization plugin's property order extension is not decoded,
	// so properties keep their metadata order.
	defaults := annotationPropertyDefaults{}
	properties := make([]sema.CallableSymbol, 0, len(cp.Property))
	for i := range cp.Property {
		s, d, err := ctx.loadProperty(&cp.Property[i], cp, nil)
		if err != nil {
			return 0, err
		}
		if d != nil {
			defaults[s.Name()] = *d
		}
		properties = append(properties, s)
		mb.addCallable(s)
	}
	for i := range cp.Constructor {
		s, err := ctx.loadConstructor(&cp.Constructor[i], info, defaults)
		if err != nil {
			return 0, err
		}
		mb.members.Constructors = append(mb.members.Constructors, s)
	}
	var companion sema.Name
	for _, n := range cp.NestedClassName {
		s, err := src.names.str(n)
		if err != nil {
			return 0, err
		}
		name := sema.NewName(s)
		nestedID := id.Nested(name)
		sym, ok, err := nested.nestedClass(nestedID, ctx)
		if err != nil {
			return 0, err
		}
		if !ok {
			continue
		}
		mb.addClassifier(name, nestedID)
		if companion == 0 {
			if st, ok := sym.Data().Status.Get(); ok && st.Has(sema.StatusCompanion) {
				companion = name
			}
		}
	}
	for i := range cp.TypeAlias {
		a := &cp.TypeAlias[i]
		name, err := src.names.name(a.Name)
		if err != nil {
			return 0, err
		}
		aliasID := id.Nested(name)
		s, err := ctx.loadTypeAlias(a, aliasID)
		if err != nil {
			return 0, err
		}
		nested.registerNestedTypeAlias(aliasID, s)
		mb.addClassifier(name, aliasID)
	}
	classType := sema.ClassType(id, nil, false)
	for i := range cp.EnumEntry {
		entry := &cp.EnumEntry[i]
		name, err := src.names.name(entry.Name.V)
		if err != nil {
			return 0, err
		}
		b := newPublicCallable(sema.CallableEnumEntry, sema.MemberCallableId(id, name), classType, sema.StatusStatic)
		if b.annotations, err = ctx.annotations.loadEnumEntryAnnotations(id, entry, ctx.names); err != nil {
			return 0, err
		}
		s := b.alloc(ctx)
		mb.members.EnumEntries = append(mb.members.EnumEntries, s)
		mb.addCallable(s)
	}
	if classKindOf(kind, kindOK) == sema.KindEnumClass {
		generateEnumMembers(ctx, id, &mb)
	}
	if id.Package() == sema.FqRoot.Child(sema.KnownKotlin) && !id.IsNested() && arrayClasses[id.ShortName().String()] {
		// addCloneForArrayIfNeeded (kotlin.Cloneable always exists on the JVM).
		supertypes = append(supertypes, sema.ClassType(cloneableID, nil, false))
		var args []sema.Projection
		if id.ShortName().String() == "Array" {
			if len(ownTypeParameters) == 0 {
				return 0, fail("kotlin.Array without a type parameter")
			}
			args = []sema.Projection{sema.InvariantOf(sema.TypeParameterType(ownTypeParameters[0], false))}
		}
		b := newPublicCallable(sema.CallableFunction, sema.MemberCallableId(id, sema.KnownClone), sema.ClassType(id, args, false), sema.StatusOverride)
		mb.addCallable(b.alloc(ctx))
	}
	// FirJvmDeserializationExtension.configureDeserializedClass -> addSerializableIfNeeded.
	if !isExpect && isSerializableInJava(id) {
		supertypes = append(supertypes, sema.ClassType(serializableID, nil, false))
	}
	contextReceiverProtos, err := table.ClassContextReceiverTypes(nil, cp)
	if err != nil {
		return 0, err
	}
	var contextReceivers []sema.TypeId
	for _, t := range contextReceiverProtos {
		ct, err := ctx.types.typ(t)
		if err != nil {
			return 0, err
		}
		contextReceivers = append(contextReceivers, ct)
	}
	var sealedInheritors []sema.ClassId
	isSealed := classModality == sema.Sealed
	if isSealed {
		sealedInheritors = make([]sema.ClassId, 0, len(cp.SealedSubclassFqName))
		for _, i := range cp.SealedSubclassFqName {
			s, err := src.names.qualifiedClassName(i)
			if err != nil {
				return 0, err
			}
			sealedInheritors = append(sealedInheritors, sema.ParseClassId(s))
		}
	}
	var valueClass *ValueClassRepresentation
	if isValue {
		if valueClass, err = loadValueClassRepresentation(ctx, cp, isInline, table, &mb.members, properties); err != nil {
			return 0, err
		}
	}
	annotations, err := ctx.annotations.loadClassAnnotations(cp, ctx.names)
	if err != nil {
		return 0, err
	}
	extras := &ClassExtras{Container: src.container, ValueClass: valueClass, ContextReceivers: contextReceivers,
		IsNewPlaceForBodyGeneration: cp.JvmClassFlags.Set && metadata.IsCompiledInJvmDefaultMode.Get(cp.JvmClassFlags.V)}
	if cp.JvmClassModuleName.Set {
		s, err := src.names.str(cp.JvmClassModuleName.V)
		if err != nil {
			return 0, err
		}
		extras.ModuleName, extras.HasModuleName = strings.Clone(s), true
	}

	members := mb.members
	sym := sema.AllocClass(id, e.origin, sema.ClassLikeKind{Tag: sema.LikeClass, Class: classKindOf(kind, kindOK)}, typeParameters, func(d *sema.ClassData) {
		d.Companion = companion
		d.Status.Set(classStatus)
		d.Supertypes.Set(supertypes)
		d.Members.Set(&members)
		d.Annotations.Set(annotations)
		if isSealed {
			d.SealedInheritors.Set(sealedInheritors)
		}
	})
	for _, t := range ownTypeParameters {
		t.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerClass, Class: sym})
	}
	classExtras.insert(sym, extras)
	return sym, nil
}

var (
	serializableID = sema.ParseClassId("java/io/Serializable")
	enumEntriesID  = sema.TopLevelClassId(sema.ParseFqName("kotlin.enums"), sema.NewName("EnumEntries"))
	getEntries     = sema.NewName("<get-entries>")
)

// generateEnumMembers is generateValuesFunction, generateValueOfFunction and
// generateEntriesGetter.
func generateEnumMembers(ctx *context, id sema.ClassId, mb *membersBuilder) {
	enumType := sema.ClassType(id, nil, false)
	values := newPublicCallable(sema.CallableFunction, sema.MemberCallableId(id, sema.KnownValues),
		sema.ClassType(arrayID, []sema.Projection{sema.InvariantOf(enumType)}, false), sema.StatusStatic)
	mb.addCallable(values.alloc(ctx))

	str := sema.ClassType(stringID, nil, false)
	param := newPublicCallable(sema.CallableValueParameter, sema.MemberCallableId(id, sema.KnownValue), str, 0).alloc(ctx)
	valueOf := newPublicCallable(sema.CallableFunction, sema.MemberCallableId(id, sema.KnownValueOf), enumType, sema.StatusStatic)
	valueOf.signature = sema.Signature{ValueParameters: []sema.ValueParam{{Name: sema.KnownValue, Type: str, Symbol: param}}}
	mb.addCallable(valueOf.alloc(ctx))

	entriesType := sema.ClassType(enumEntriesID, []sema.Projection{sema.InvariantOf(enumType)}, false)
	entriesID := sema.MemberCallableId(id, sema.KnownEntries)
	getter := newPublicCallable(sema.CallableFunction, sema.CallableId{Package: entriesID.Package, Class: entriesID.Class, Name: getEntries},
		entriesType, sema.StatusStatic).alloc(ctx)
	entries := newPublicCallable(sema.CallableProperty, entriesID, entriesType, sema.StatusStatic)
	entries.accessors = &sema.PropertyAccessors{Getter: getter}
	mb.addCallable(entries.alloc(ctx))
}

// loadValueClassRepresentation is loadValueClassRepresentation.
func loadValueClassRepresentation(ctx *context, cp *proto.Class, isInline bool, table *metadata.TypeTable, members *sema.ClassMembers,
	properties []sema.CallableSymbol) (*ValueClassRepresentation, error) {
	var primary sema.CallableSymbol
	primaries := 0
	for _, c := range members.Constructors {
		if e := CallableExtrasOf(c); e != nil && e.IsPrimaryConstructor {
			primary = c
			primaries++
		}
	}
	if primaries != 1 {
		primary = 0
	}
	parameters := func(c sema.CallableSymbol) []ValueClassField {
		sig, ok := c.Data().Signature.Get()
		if !ok {
			return nil
		}
		out := make([]ValueClassField, len(sig.ValueParameters))
		for i, p := range sig.ValueParameters {
			out[i] = ValueClassField{p.Name, p.Type}
		}
		return out
	}
	if !isInline {
		m, ok := metadata.ModalityOf(cp.FlagsOrDefault())
		if ok && (m == proto.ModalityAbstract || m == proto.ModalitySealed) {
			return &ValueClassRepresentation{Kind: ValueClassFull}, nil
		}
		var fields []ValueClassField
		if primary != 0 {
			fields = parameters(primary)
		}
		return &ValueClassRepresentation{Kind: ValueClassFull, Fields: fields, HasFields: true}, nil
	}
	className, err := ctx.names.qualifiedClassName(cp.FqName)
	if err != nil {
		return nil, err
	}
	isRigid := func(t sema.TypeId) bool { return t.Kind() != sema.KFlexible && t.Kind() != sema.KDynamic }
	if cp.InlineClassUnderlyingPropertyName.Set {
		propertyName, err := ctx.names.name(cp.InlineClassUnderlyingPropertyName.V)
		if err != nil {
			return nil, err
		}
		fromMetadata, err := table.InlineClassUnderlyingType(cp)
		if err != nil {
			return nil, err
		}
		var underlying sema.TypeId
		if fromMetadata != nil {
			if underlying, err = ctx.types.rigidType(fromMetadata); err != nil {
				return nil, err
			}
		} else {
			var found sema.CallableSymbol
			count := 0
			for _, p := range properties {
				d := p.Data()
				sig, _ := d.Signature.Get()
				st, _ := d.Status.Get()
				if p.Name() == propertyName && sig != nil && sig.Receiver == 0 && len(sig.ContextParameters) == 0 && !st.Has(sema.StatusStatic) {
					found = p
					count++
				}
			}
			if count == 1 {
				if t, ok := found.Data().ReturnType.Get(); ok && isRigid(t) {
					underlying = t
				}
			}
		}
		if underlying == 0 {
			return nil, fail("cannot determine underlying type for value class %s with property %s", className, propertyName)
		}
		return &ValueClassRepresentation{Kind: ValueClassInline, UnderlyingPropertyName: propertyName, UnderlyingType: underlying}, nil
	}
	// Versions before 1.5 did not write inlineClassUnderlyingPropertyName.
	if primary != 0 {
		if ps := parameters(primary); len(ps) == 1 && isRigid(ps[0].Type) {
			return &ValueClassRepresentation{Kind: ValueClassInline, UnderlyingPropertyName: ps[0].Name, UnderlyingType: ps[0].Type}, nil
		}
	}
	return nil, fail("cannot determine underlying property for value class %s", className)
}
