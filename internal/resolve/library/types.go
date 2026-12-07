package library

// Port of FirTypeDeserializer.kt (with computeTypeAttributes of CopyUtils.kt and
// JavaAwareFlexibleTypeFactory of JvmClassFileBasedSymbolProvider.kt) via
// crates/kestrel_resolve/src/library/types.rs. Classifiers are referenced by ClassId (lookup
// tags), so no symbol is loaded while types are built. kotlinc 2.4.21 has no rich error union
// types in metadata (R4), so toUnionIfNecessary is the identity.

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// flexibleTypeFactory is FirTypeDeserializer.FlexibleTypeFactory.
type flexibleTypeFactory uint8

const (
	// flexibleDefault is FlexibleTypeFactory.Default (built-ins).
	flexibleDefault flexibleTypeFactory = iota
	// flexibleJavaAware is JavaAwareFlexibleTypeFactory: jvm_is_raw makes a raw type.
	flexibleJavaAware
)

type protoTypeParam struct {
	id    int32
	param sema.TypeParamId
}

type namedTypeParam struct {
	name  sema.Name
	param sema.TypeParamId
}

// typeDeserializer is FirTypeDeserializer.
type typeDeserializer struct {
	names       *names
	table       *metadata.TypeTable
	annotations annotationDeserializer
	flexible    flexibleTypeFactory
	// own is typeParameterDescriptors (proto id -> symbol), in declaration order.
	own []protoTypeParam
	// ownNames is typeParameterNames (own only).
	ownNames []namedTypeParam
	parent   *typeDeserializer
	// active are the proto types being deserialized: a type table whose ids form a cycle
	// (through outer types, abbreviations, arguments or flexible bounds) is malformed, and
	// would otherwise recurse without end.
	active []*proto.Type
}

func convertVariance(v proto.Variance) sema.Variance {
	switch v {
	case proto.VarianceIn:
		return sema.In
	case proto.VarianceOut:
		return sema.Out
	}
	return sema.Invariant
}

func kotlinClass(name string) sema.ClassId {
	return sema.TopLevelClassId(sema.FqRoot.Child(sema.KnownKotlin), sema.NewName(name))
}

var (
	anyID          = kotlinClass("Any")
	nothingID      = kotlinClass("Nothing")
	unitID         = kotlinClass("Unit")
	stringID       = kotlinClass("String")
	arrayID        = kotlinClass("Array")
	cloneableID    = kotlinClass("Cloneable")
	enumID         = kotlinClass("Enum")
	coroutines     = sema.ParseFqName("kotlin.coroutines")
	reflectPkg     = sema.ParseFqName("kotlin.reflect")
	continuationID = sema.TopLevelClassId(coroutines, sema.NewName("Continuation"))
)

// nullableAny is session.builtinTypes.nullableAnyType.
func nullableAny() sema.TypeId { return sema.ClassType(anyID, nil, true) }

func newTypeDeserializer(n *names, table *metadata.TypeTable, annotations annotationDeserializer, flexible flexibleTypeFactory,
	protos []proto.TypeParameter, parent *typeDeserializer) (*typeDeserializer, error) {
	d := &typeDeserializer{names: n, table: table, annotations: annotations, flexible: flexible, parent: parent}
	if len(protos) == 0 {
		return d, nil
	}
	allocated := make([]sema.TypeParamId, len(protos))
	for i := range protos {
		p := &protos[i]
		name, err := n.name(p.Name)
		if err != nil {
			return nil, err
		}
		id := sema.AllocTypeParam(name, convertVariance(p.VarianceOrDefault()), p.ReifiedOrDefault())
		as, err := annotations.loadTypeParameterAnnotations(p, n)
		if err != nil {
			return nil, err
		}
		id.Data().Annotations.Set(as)
		// typeParameterNames[name] = symbol / result[proto.id] = symbol: a later parameter
		// with the same key replaces the earlier one in place.
		replaced := false
		for j := range d.ownNames {
			if d.ownNames[j].name == name {
				d.ownNames[j].param, replaced = id, true
				break
			}
		}
		if !replaced {
			d.ownNames = append(d.ownNames, namedTypeParam{name, id})
		}
		replaced = false
		for j := range d.own {
			if d.own[j].id == p.Id {
				d.own[j].param, replaced = id, true
				break
			}
		}
		if !replaced {
			d.own = append(d.own, protoTypeParam{p.Id, id})
		}
		allocated[i] = id
	}
	var buf []*proto.Type
	for i := range protos {
		var err error
		buf, err = table.UpperBounds(buf[:0], &protos[i])
		if err != nil {
			return nil, err
		}
		bounds := make([]sema.TypeId, 0, max(len(buf), 1))
		for _, b := range buf {
			t, err := d.typ(b)
			if err != nil {
				return nil, err
			}
			bounds = append(bounds, t)
		}
		// addDefaultBoundIfNecessary.
		if len(bounds) == 0 {
			bounds = append(bounds, nullableAny())
		}
		allocated[i].Data().Bounds.Set(bounds)
	}
	return d, nil
}

// ownTypeParameters is ownTypeParameters.
func (d *typeDeserializer) ownTypeParameters() []sema.TypeParamId {
	out := make([]sema.TypeParamId, len(d.own))
	for i, p := range d.own {
		out[i] = p.param
	}
	return out
}

// computeClassifier: local classes are replaced by kotlin.Any.
func (d *typeDeserializer) computeClassifier(index int32) (sema.ClassId, error) {
	id, err := d.names.classID(index)
	if err != nil {
		return 0, err
	}
	if id.IsLocal() {
		return anyID, nil
	}
	return id, nil
}

// typeParameterSymbol is typeParameterSymbol.
func (d *typeDeserializer) typeParameterSymbol(id int32) (sema.TypeParamId, bool) {
	for ; d != nil; d = d.parent {
		for _, p := range d.own {
			if p.id == id {
				return p.param, true
			}
		}
	}
	return 0, false
}

// classifier is the type constructor of a type: a class id, or a type parameter (class 0).
type classifier struct {
	class sema.ClassId
	param sema.TypeParamId
}

func (d *typeDeserializer) typeSymbol(p *proto.Type) (classifier, bool, error) {
	switch {
	case p.ClassName.Set:
		c, err := d.computeClassifier(p.ClassName.V)
		return classifier{class: c}, err == nil, err
	case p.TypeAliasName.Set:
		c, err := d.computeClassifier(p.TypeAliasName.V)
		return classifier{class: c}, err == nil, err
	case p.TypeParameter.Set:
		t, ok := d.typeParameterSymbol(p.TypeParameter.V)
		return classifier{param: t}, ok, nil
	case p.TypeParameterName.Set:
		s, err := d.names.str(p.TypeParameterName.V)
		if err != nil {
			return classifier{}, false, err
		}
		for _, n := range d.ownNames {
			if n.name.String() == s {
				return classifier{param: n.param}, true, nil
			}
		}
	}
	return classifier{}, false, nil
}

// attributesFromAnnotations is loadTypeAnnotations(..).computeTypeAttributes(..).
func (d *typeDeserializer) attributesFromAnnotations(p *proto.Type) (*sema.Attrs, error) {
	as, err := d.annotations.loadTypeAnnotations(p, d.names)
	if err != nil {
		return nil, err
	}
	return computeTypeAttributes(as), nil
}

// typ is type(proto) / typeRef(proto).coneType.
func (d *typeDeserializer) typ(p *proto.Type) (sema.TypeId, error) {
	attrs, err := d.attributesFromAnnotations(p)
	if err != nil {
		return 0, err
	}
	return d.typeWithAttributes(p, attrs)
}

// rigidType is rigidType(proto).
func (d *typeDeserializer) rigidType(p *proto.Type) (sema.TypeId, error) {
	attrs, err := d.attributesFromAnnotations(p)
	if err != nil {
		return 0, err
	}
	t, ok, err := d.rigidTypeWithAttributes(p, attrs)
	if err != nil || ok {
		return t, err
	}
	return deserializationError("?!id:0"), nil
}

func (d *typeDeserializer) typeWithAttributes(p *proto.Type, attrs *sema.Attrs) (sema.TypeId, error) {
	if p.FlexibleTypeCapabilitiesId.Set {
		lower, okLower, err := d.rigidTypeWithAttributes(p, attrs)
		if err != nil {
			return 0, err
		}
		upperProto, err := d.table.FlexibleUpperBound(p)
		if err != nil {
			return 0, err
		}
		if upperProto == nil {
			return 0, fail("flexible type without an upper bound")
		}
		upper, okUpper, err := d.rigidTypeWithAttributes(upperProto, attrs)
		if err != nil {
			return 0, err
		}
		if okLower && okUpper && lower.Kind() == sema.KClass && lower.ClassId() == nothingID &&
			upper.Kind() == sema.KClass && upper.ClassId() == anyID {
			// Both factories delegate to Default.createDynamicType = ConeDynamicUnsupported.
			return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Dynamic types are not supported on this platform"}), nil
		}
		if !okLower || !okUpper {
			return 0, fail("flexible type with an unresolved bound")
		}
		return d.createFlexibleType(p, lower, upper)
	}
	t, ok, err := d.rigidTypeWithAttributes(p, attrs)
	if err != nil || ok {
		return t, err
	}
	return deserializationError("?!id:0"), nil
}

func (d *typeDeserializer) createFlexibleType(p *proto.Type, lower, upper sema.TypeId) (sema.TypeId, error) {
	if d.flexible == flexibleJavaAware && p.JvmIsRaw.Set {
		// ConeRawType.create: class-like bounds; the lower bound carries the RAW attribute.
		if lower.Kind() != sema.KClass || upper.Kind() != sema.KClass {
			return 0, fail("Raw bounds are expected to be class-like types, but %s and %s were found", sema.RenderType(lower), sema.RenderType(upper))
		}
		a := *lower.Attrs()
		a.Flags |= sema.AttrRaw
		return sema.FlexibleType(lower.WithAttrs(&a), upper), nil
	}
	return sema.FlexibleType(lower, upper), nil
}

func (d *typeDeserializer) collectAllArguments(p *proto.Type, out []*proto.TypeArgument) ([]*proto.TypeArgument, error) {
	var visited []*proto.Type
	for p != nil {
		for _, v := range visited {
			if v == p {
				return nil, fail("cyclic outer type in the type table")
			}
		}
		visited = append(visited, p)
		for i := range p.Argument {
			out = append(out, &p.Argument[i])
		}
		outer, err := d.table.OuterType(p)
		if err != nil {
			return nil, err
		}
		p = outer
	}
	return out, nil
}

func (d *typeDeserializer) rigidTypeWithAttributes(p *proto.Type, attrs *sema.Attrs) (sema.TypeId, bool, error) {
	for _, a := range d.active {
		if a == p {
			return 0, false, fail("cyclic type reference in the type table")
		}
	}
	d.active = append(d.active, p)
	defer func() { d.active = d.active[:len(d.active)-1] }()
	c, ok, err := d.typeSymbol(p)
	if err != nil || !ok {
		return 0, false, err
	}
	nullable := p.NullableOrDefault()
	flags := p.Flags.V
	if c.class == 0 {
		spec := sema.TypeSpec{Kind: sema.KTypeParameter, Param: c.param, Nullable: nullable, Attrs: attrs}
		if metadata.DefinitelyNotNullType.Get(flags) {
			// ConeDefinitelyNotNullType.create(.., avoidComprehensiveCheck = true).
			spec.Nullable = false
			return sema.DefinitelyNotNullType(sema.Intern(spec)), true, nil
		}
		return sema.Intern(spec), true, nil
	}
	argumentProtos, err := d.collectAllArguments(p, nil)
	if err != nil {
		return 0, false, err
	}
	arguments := make([]sema.Projection, len(argumentProtos))
	for i, a := range argumentProtos {
		if arguments[i], err = d.typeArgument(a); err != nil {
			return 0, false, err
		}
	}
	// extractSingleExtensionKindForDeserializedConeType only finds kinds registered by
	// compiler plugins (none here).
	var classLike sema.TypeId
	if metadata.SuspendType.Get(flags) {
		classLike = createSuspendFunctionType(c.class, arguments, nullable, attrs)
	} else {
		classLike = sema.ClassTypeWithAttrs(c.class, arguments, nullable, attrs)
	}
	abbreviated, err := d.table.AbbreviatedType(p)
	if err != nil {
		return 0, false, err
	}
	if abbreviated != nil {
		a, ok, err := d.rigidTypeWithAttributes(abbreviated, attrs)
		if err != nil {
			return 0, false, err
		}
		if ok {
			na := *classLike.Attrs()
			na.Abbreviation = a
			classLike = classLike.WithAttrs(&na)
		}
	}
	return classLike, true, nil
}

// typeArgument is typeArgument.
func (d *typeDeserializer) typeArgument(a *proto.TypeArgument) (sema.Projection, error) {
	proj := a.ProjectionOrDefault()
	if proj == proto.ProjectionStar {
		return sema.StarProjection, nil
	}
	tp, err := d.table.ArgumentType(a)
	if err != nil {
		return sema.Projection{}, err
	}
	var t sema.TypeId
	if tp != nil {
		if t, err = d.typ(tp); err != nil {
			return sema.Projection{}, err
		}
	} else {
		t = deserializationError("No type recorded")
	}
	switch proj {
	case proto.ProjectionIn:
		return sema.InOf(t), nil
	case proto.ProjectionOut:
		return sema.OutOf(t), nil
	}
	return sema.InvariantOf(t), nil
}

func deserializationError(message string) sema.TypeId {
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: message})
}

// functionClassTypeParameterCount is the number of type parameters of a built-in function
// class (toSymbol(session).typeParameters), for the classes a suspend function type can be
// serialized with.
func functionClassTypeParameterCount(id sema.ClassId) (int, bool) {
	pkg := id.Package().String()
	name := id.Relative().String()
	var prefix string
	switch {
	case pkg == "kotlin":
		prefix = "Function"
	case pkg == "kotlin.coroutines":
		prefix = "SuspendFunction"
	case pkg == "kotlin.reflect" && strings.HasPrefix(name, "KSuspendFunction"):
		prefix = "KSuspendFunction"
	case pkg == "kotlin.reflect":
		prefix = "KFunction"
	default:
		return 0, false
	}
	arity, ok := strings.CutPrefix(name, prefix)
	if !ok || arity == "" || (len(arity) > 1 && arity[0] == '0') {
		return 0, false
	}
	for i := 0; i < len(arity); i++ {
		if arity[i] < '0' || arity[i] > '9' {
			return 0, false
		}
	}
	n, err := strconv.Atoi(arity)
	if err != nil {
		return 0, false
	}
	return n + 1, true
}

func suspendFunction(arity int) sema.ClassId {
	return sema.TopLevelClassId(coroutines, sema.NewName("SuspendFunction"+strconv.Itoa(arity)))
}

// createSuspendFunctionType is createSuspendFunctionType.
func createSuspendFunctionType(constructor sema.ClassId, arguments []sema.Projection, nullable bool, attrs *sema.Attrs) sema.TypeId {
	if n, ok := functionClassTypeParameterCount(constructor); ok {
		switch n - len(arguments) {
		case 0:
			if t, ok := createSuspendFunctionTypeForBasicCase(constructor, arguments, nullable, attrs); ok {
				return t
			}
		case 1:
			if len(arguments) > 0 {
				return sema.ClassTypeWithAttrs(suspendFunction(len(arguments)-1), arguments, nullable, attrs)
			}
		}
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "Bad suspend function in metadata with constructor: " + constructor.String()})
}

// createSuspendFunctionTypeForBasicCase is createSuspendFunctionTypeForBasicCase.
func createSuspendFunctionTypeForBasicCase(constructor sema.ClassId, arguments []sema.Projection, nullable bool, attrs *sema.Attrs) (sema.TypeId, bool) {
	if len(arguments) < 2 {
		return 0, false
	}
	a := arguments[len(arguments)-2]
	if a.IsStar() {
		return 0, false
	}
	continuation := a.Type.LowerBoundIfFlexible()
	if continuation.Kind() != sema.KClass {
		return 0, false
	}
	continuationArgs := continuation.TypeArguments()
	if len(continuationArgs) != 1 || continuation.ClassId() != continuationID {
		return sema.ClassTypeWithAttrs(constructor, arguments, nullable, attrs), true
	}
	valueParameters := arguments[:len(arguments)-2]
	newArguments := make([]sema.Projection, 0, len(valueParameters)+1)
	newArguments = append(newArguments, valueParameters...)
	newArguments = append(newArguments, continuationArgs[0])
	return sema.ClassTypeWithAttrs(suspendFunction(len(valueParameters)), newArguments, nullable, attrs), true
}

// computeTypeAttributes is List<FirAnnotation>.computeTypeAttributes(session,
// shouldExpandTypeAliases = false).
func computeTypeAttributes(annotations []sema.AnnotationValue) *sema.Attrs {
	if len(annotations) == 0 {
		return nil
	}
	a := &sema.Attrs{}
	for i := range annotations {
		an := &annotations[i]
		switch an.ClassId.String() {
		case "kotlin/internal/Exact":
			a.Flags |= sema.AttrExact
		case "kotlin/internal/NoInfer":
			a.Flags |= sema.AttrNoInfer
		case "kotlin/ExtensionFunctionType":
			a.Flags |= sema.AttrExtensionFunctionType
		case "kotlin/ContextFunctionTypeParams":
			count := int64(0)
			for _, arg := range an.Arguments {
				if arg.Name.String() == "count" && arg.Value.Kind == sema.ConstInt {
					count = arg.Value.I
					break
				}
			}
			a.ContextFunctionTypeParams = uint8(min(max(count, 0), 255))
		case "kotlin/ParameterName":
			// ParameterNameTypeAttribute(name) of the `name` argument.
			a.Flags |= sema.AttrParameterName
			for _, arg := range an.Arguments {
				if arg.Name.String() == "name" && arg.Value.Kind == sema.ConstString {
					a.ParameterName = sema.NewName(arg.Value.S)
					break
				}
			}
		case "kotlin/UnsafeVariance":
			a.Flags |= sema.AttrUnsafeVariance
		case "kotlin/jvm/internal/EnhancedNullability":
			a.Flags |= sema.AttrEnhancedNullability
		default:
			a.Annotations = append(a.Annotations, an.ClassId)
		}
	}
	return a
}
