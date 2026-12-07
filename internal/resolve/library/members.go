package library

// Port of FirMemberDeserializer (FirMemberDeserializer.kt) via
// crates/kestrel_resolve/src/library/members.rs. Declarations become CallableSymbols with all
// phase data filled at creation; KDoc is not loaded; contracts are kept in a side table.

import (
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
)

// visibilityOf is ProtoEnumFlags.visibility.
func visibilityOf(v proto.Visibility, ok bool) sema.Visibility {
	if !ok {
		return sema.Private
	}
	switch v {
	case proto.VisibilityInternal:
		return sema.Internal
	case proto.VisibilityPrivate:
		return sema.Private
	case proto.VisibilityPrivateToThis:
		return sema.PrivateToThis
	case proto.VisibilityProtected:
		return sema.Protected
	case proto.VisibilityPublic:
		return sema.Public
	case proto.VisibilityLocal:
		return sema.LocalVisibility
	}
	return sema.Private
}

// modalityOf is ProtoEnumFlags.modality.
func modalityOf(m proto.Modality, ok bool) sema.Modality {
	if !ok {
		return sema.Final
	}
	switch m {
	case proto.ModalityOpen:
		return sema.Open
	case proto.ModalityAbstract:
		return sema.Abstract
	case proto.ModalitySealed:
		return sema.Sealed
	}
	return sema.Final
}

func flagVisibility(flags int32) sema.Visibility { return visibilityOf(metadata.VisibilityOf(flags)) }
func flagModality(flags int32) sema.Modality     { return modalityOf(metadata.ModalityOf(flags)) }

func returnValueStatus(f metadata.FlagField, flags int32) ReturnValueStatus {
	s, ok := metadata.ReturnValueStatusOf(f, flags)
	if !ok {
		return ReturnValueUnspecified
	}
	switch s {
	case proto.ReturnValueStatusMustUse:
		return ReturnValueMustUse
	case proto.ReturnValueStatusExplicitlyIgnorable:
		return ReturnValueExplicitlyIgnorable
	}
	return ReturnValueUnspecified
}

func flag(cond bool, f uint32) uint32 {
	if cond {
		return f
	}
	return 0
}

func status(v sema.Visibility, m sema.Modality, flags uint32) sema.Status {
	return sema.Status{Visibility: v, Modality: m, Flags: flags}
}

func unitType() sema.TypeId { return sema.ClassType(unitID, nil, false) }

// isUnsignedType is isUnsignedTypeOrNullableUnsignedType.
func isUnsignedType(t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	c := t.ClassId()
	if c.Package() != sema.FqRoot.Child(sema.KnownKotlin) {
		return false
	}
	switch c.Relative().String() {
	case "UByte", "UShort", "UInt", "ULong":
		return true
	}
	return false
}

// callableBuild is everything a deserialized callable carries; it is allocated in one go so
// the symbol is complete before anyone can see it.
type callableBuild struct {
	kind           sema.CallableKind
	id             sema.CallableId
	typeParameters []sema.TypeParamId
	// ownsTypeParameters: the type parameters are this callable's (constructors reuse the
	// class's).
	ownsTypeParameters bool
	status             sema.Status
	signature          sema.Signature
	returnType         sema.TypeId
	annotations        []sema.AnnotationValue
	accessors          *sema.PropertyAccessors
	constant           *sema.ConstValue
	extras             *CallableExtras
}

func newCallable(kind sema.CallableKind, id sema.CallableId, st sema.Status, returnType sema.TypeId) *callableBuild {
	return &callableBuild{kind: kind, id: id, ownsTypeParameters: true, status: st, returnType: returnType}
}

// newPublicCallable is a public final member (generated enum members, enum entries, clone).
func newPublicCallable(kind sema.CallableKind, id sema.CallableId, returnType sema.TypeId, flags uint32) *callableBuild {
	return newCallable(kind, id, status(sema.Public, sema.Final, flags), returnType)
}

// callableStorage backs the Onces of a deserialized callable: one allocation per symbol.
type callableStorage struct {
	status      sema.Status
	signature   sema.Signature
	sigPtr      *sema.Signature
	returnType  sema.TypeId
	annotations []sema.AnnotationValue
	accessors   sema.PropertyAccessors
	constant    *sema.ConstValue
}

func (b *callableBuild) alloc(c *context) sema.CallableSymbol {
	st := &callableStorage{status: b.status, signature: b.signature, returnType: b.returnType, annotations: b.annotations, constant: b.constant}
	st.sigPtr = &st.signature
	sym := sema.AllocCallable(b.kind, b.id, c.env.origin, func(d *sema.CallableData) {
		if b.kind == sema.CallableValueParameter {
			d.DispatchClass = 0
		}
		d.TypeParameters = b.typeParameters
		d.Status.SetPointer(&st.status)
		d.Signature.SetPointer(&st.sigPtr)
		d.ReturnType.SetPointer(&st.returnType)
		d.Annotations.SetPointer(&st.annotations)
		if b.accessors != nil {
			st.accessors = *b.accessors
			d.Accessors.SetPointer(&st.accessors)
		}
		d.Constant.SetPointer(&st.constant)
	})
	if b.ownsTypeParameters {
		for _, p := range b.typeParameters {
			p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: sym})
		}
	}
	if b.extras != nil {
		callableExtras.insert(sym, b.extras)
	}
	return sym
}

// annotationPropertyDefaults: annotation class property name -> default value
// (loadAnnotationPropertyDefaultValue), the default of the matching constructor parameter for
// libraries compiled before 2.2.
type annotationPropertyDefaults map[sema.Name]sema.ConstValue

// classInfo are the class-level facts the member deserializer needs (upstream reads them from
// the class builder).
type classInfo struct {
	proto   *proto.Class
	classID sema.ClassId
	// typeParameters: own, then the captured outer ones of inner classes.
	typeParameters    []sema.TypeParamId
	ownTypeParameters []sema.TypeParamId
	isInner           bool
	isAnnotationClass bool
}

func hasReceiverFunction(f *proto.Function) bool {
	return f.ReceiverType != nil || f.ReceiverTypeId.Set
}
func hasReceiverProperty(p *proto.Property) bool {
	return p.ReceiverType != nil || p.ReceiverTypeId.Set
}

// loadTypeAlias is loadTypeAlias.
func (c *context) loadTypeAlias(p *proto.TypeAlias, id sema.ClassId) (sema.ClassSymbol, error) {
	flags := p.FlagsOrDefault()
	local, err := c.childForCallable(p.TypeParameter)
	if err != nil {
		return 0, err
	}
	annotations, err := c.annotations.loadTypeAliasAnnotations(p, local.names)
	if err != nil {
		return 0, err
	}
	expandedProto, err := c.table.TypeAliasExpandedType(p)
	if err != nil {
		return 0, err
	}
	expanded, err := local.types.typ(expandedProto)
	if err != nil {
		return 0, err
	}
	params := local.types.ownTypeParameters()
	st := status(flagVisibility(flags), sema.Final, flag(metadata.IsExpectClass.Get(flags), sema.StatusExpect))
	sym := sema.AllocClass(id, c.env.origin, sema.ClassLikeKind{Tag: sema.LikeTypeAlias}, params, func(d *sema.ClassData) {
		d.Status.Set(st)
		d.AliasExpansion.Set(expanded)
		d.Annotations.Set(annotations)
	})
	for _, t := range params {
		t.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerTypeAlias, Class: sym})
	}
	return sym, nil
}

// loadFunction is loadFunction.
func (c *context) loadFunction(p *proto.Function, class *proto.Class, container *ContainerSource) (sema.CallableSymbol, error) {
	flags := metadata.FunctionFlags(p)
	var receiverAnnotations []sema.AnnotationValue
	var err error
	if hasReceiverFunction(p) {
		if receiverAnnotations, err = c.annotations.loadExtensionReceiverParameterAnnotations(callableProto{function: p}, c.names, c.table, kindOthers); err != nil {
			return 0, err
		}
	}
	name, err := c.names.name(p.Name)
	if err != nil {
		return 0, err
	}
	local, err := c.childForCallable(p.TypeParameter)
	if err != nil {
		return 0, err
	}
	returnProto, err := local.table.FunctionReturnType(p)
	if err != nil {
		return 0, err
	}
	returnType, err := local.types.typ(returnProto)
	if err != nil {
		return 0, err
	}
	receiverProto, err := local.table.FunctionReceiverType(p)
	if err != nil {
		return 0, err
	}
	var receiver sema.TypeId
	if receiverProto != nil {
		if receiver, err = local.types.typ(receiverProto); err != nil {
			return 0, err
		}
	}
	st := status(flagVisibility(flags), flagModality(flags),
		flag(metadata.IsExpectFunction.Get(flags), sema.StatusExpect)|
			flag(metadata.IsOperator.Get(flags), sema.StatusOperator)|
			flag(metadata.IsInfix.Get(flags), sema.StatusInfix)|
			flag(metadata.IsInline.Get(flags), sema.StatusInline)|
			flag(metadata.IsTailrec.Get(flags), sema.StatusTailrec)|
			flag(metadata.IsExternalFunction.Get(flags), sema.StatusExternal)|
			flag(metadata.IsSuspend.Get(flags), sema.StatusSuspend)|
			flag(metadata.IsStaticFunction.Get(flags), sema.StatusStatic)|
			flag(!metadata.IsFunctionWithNonStableParameterNames.Get(flags), sema.StatusHasStableParameterNames))
	valueParameters, err := local.valueParameters(p.ValueParameter, callableProto{function: p}, kindOthers, class, false, nil)
	if err != nil {
		return 0, err
	}
	annotations, err := c.annotations.loadFunctionAnnotations(p, local.names, local.table)
	if err != nil {
		return 0, err
	}
	legacy, err := c.table.FunctionContextReceiverTypes(nil, p)
	if err != nil {
		return 0, err
	}
	contextParameters, err := local.contextParameters(p.ContextParameter, legacy, callableProto{function: p}, kindOthers, class)
	if err != nil {
		return 0, err
	}
	b := newCallable(sema.CallableFunction, c.callableID(name), st, returnType)
	b.typeParameters = local.types.ownTypeParameters()
	b.signature = sema.Signature{Receiver: receiver, ContextParameters: contextParameters, ValueParameters: valueParameters}
	b.annotations = annotations
	b.extras = &CallableExtras{Container: container, ReceiverAnnotations: receiverAnnotations,
		ReturnValueStatus: returnValueStatus(metadata.ReturnValueStatusFunction, flags)}
	var resolved *contract.ResolvedContract
	if p.Contract != nil {
		if resolved, err = local.loadContract(p.Contract, contractOwnerOf(&b.signature, nil)); err != nil {
			return 0, err
		}
	}
	sym := b.alloc(c)
	if resolved != nil {
		contracts.insert(sym, resolved)
	}
	return sym, nil
}

// loadProperty is loadProperty. The second result is, for annotation class properties, the
// default value read from the annotation method (upstream's initializer).
func (c *context) loadProperty(p *proto.Property, class *proto.Class, container *ContainerSource) (sema.CallableSymbol, *sema.ConstValue, error) {
	flags := metadata.PropertyFlags(p)
	name, err := c.names.name(p.Name)
	if err != nil {
		return 0, nil, err
	}
	local, err := c.childForCallable(p.TypeParameter)
	if err != nil {
		return 0, nil, err
	}
	// Flags.getAccessorFlags(HAS_ANNOTATIONS, VISIBILITY, MODALITY, false, false, false).
	defaultAccessorFlags := metadata.DefaultAccessorFlags(p)
	returnProto, err := c.table.PropertyReturnType(p)
	if err != nil {
		return 0, nil, err
	}
	returnType, err := local.types.typ(returnProto)
	if err != nil {
		return 0, nil, err
	}
	hasGetter := metadata.HasGetter.Get(flags)
	var receiverAnnotations []sema.AnnotationValue
	if hasGetter && hasReceiverProperty(p) {
		if receiverAnnotations, err = c.annotations.loadExtensionReceiverParameterAnnotations(callableProto{property: p}, local.names, local.table, kindPropertyGetter); err != nil {
			return 0, nil, err
		}
	}
	propertyModality := flagModality(flags)
	isVar := metadata.IsVar.Get(flags)
	isFromAnnotation := false
	if class != nil {
		k := metadata.ClassKindFlag.Value(class.FlagsOrDefault())
		isFromAnnotation = k == int32(proto.ClassKindAnnotationClass)
	}
	receiverProto, err := c.table.PropertyReceiverType(p)
	if err != nil {
		return 0, nil, err
	}
	var receiver sema.TypeId
	if receiverProto != nil {
		if receiver, err = local.types.typ(receiverProto); err != nil {
			return 0, nil, err
		}
	}
	rawFlags := p.FlagsOrDefault()
	isStatic := metadata.IsStaticProperty.Get(flags)
	st := status(flagVisibility(flags), propertyModality,
		flag(metadata.IsExpectProperty.Get(flags), sema.StatusExpect)|
			flag(metadata.IsConst.Get(flags), sema.StatusConst)|
			flag(metadata.IsLateinit.Get(flags), sema.StatusLateinit)|
			flag(metadata.IsExternalProperty.Get(flags), sema.StatusExternal)|
			flag(isStatic, sema.StatusStatic)|
			flag(isVar, sema.StatusIsVar)|
			flag(metadata.IsDelegated.Get(rawFlags), sema.StatusDelegated))
	// isLoadingOfAnnotationsOnAnnotationPropertiesEnabled is false with the JVM deserialization
	// extension (JvmLoadAnnotationsOnAnnotationProperties is off by default).
	var annotations []sema.AnnotationValue
	if !isFromAnnotation {
		if annotations, err = c.annotations.loadPropertyAnnotations(p, class, local.names, local.table); err != nil {
			return 0, nil, err
		}
	}
	backingFieldAnnotations, err := c.annotations.loadPropertyBackingFieldAnnotations(p, local.names, local.table)
	if err != nil {
		return 0, nil, err
	}
	delegated, err := c.annotations.loadPropertyDelegatedFieldAnnotations(p, local.names, local.table)
	if err != nil {
		return 0, nil, err
	}
	backingFieldAnnotations = append(backingFieldAnnotations, delegated...)

	id := c.callableID(name)
	accessorStatic := metadata.IsStaticProperty.Get(rawFlags)
	backing := newCallable(sema.CallableField, id, st, returnType)
	backing.annotations = backingFieldAnnotations
	backingField := backing.alloc(c)
	accessorStatus := func(af int32) sema.Status {
		if metadata.IsNotDefault.Get(af) {
			return status(flagVisibility(af), flagModality(af),
				flag(metadata.IsInlineAccessor.Get(af), sema.StatusInline)|
					flag(metadata.IsExternalAccessor.Get(af), sema.StatusExternal)|
					flag(accessorStatic, sema.StatusStatic))
		}
		return status(flagVisibility(af), propertyModality, flag(accessorStatic, sema.StatusStatic))
	}
	var getter, setter sema.CallableSymbol
	if hasGetter {
		getterFlags := defaultAccessorFlags
		if p.GetterFlags.Set {
			getterFlags = p.GetterFlags.V
		}
		g := newCallable(sema.CallableFunction, sema.CallableId{Package: id.Package, Class: id.Class, Name: sema.NewName("<get-" + name.String() + ">")},
			accessorStatus(getterFlags), returnType)
		if g.annotations, err = c.annotations.loadPropertyGetterAnnotations(p, local.names, local.table, getterFlags); err != nil {
			return 0, nil, err
		}
		getter = g.alloc(c)
	}
	if metadata.HasSetter.Get(flags) {
		setterFlags := defaultAccessorFlags
		if p.SetterFlags.Set {
			setterFlags = p.SetterFlags.V
		}
		setterID := sema.CallableId{Package: id.Package, Class: id.Class, Name: sema.NewName("<set-" + name.String() + ">")}
		var params []sema.ValueParam
		if metadata.IsNotDefault.Get(setterFlags) {
			if p.SetterValueParameter == nil {
				return 0, nil, fail("property %s has a non-default setter without a value parameter", name)
			}
			vps := []proto.ValueParameter{*p.SetterValueParameter}
			if params, err = local.valueParameters(vps, callableProto{property: p}, kindPropertySetter, class, false, nil); err != nil {
				return 0, nil, err
			}
		} else {
			param := newCallable(sema.CallableValueParameter, sema.CallableId{Package: setterID.Package, Class: setterID.Class, Name: sema.KnownSetValueParameter},
				status(sema.LocalVisibility, sema.Final, 0), returnType).alloc(c)
			params = []sema.ValueParam{{Name: sema.KnownSetValueParameter, Type: returnType, Symbol: param}}
		}
		s := newCallable(sema.CallableFunction, setterID, accessorStatus(setterFlags), unitType())
		s.signature.ValueParameters = params
		if s.annotations, err = c.annotations.loadPropertySetterAnnotations(p, local.names, local.table, setterFlags); err != nil {
			return 0, nil, err
		}
		setter = s.alloc(c)
	}
	unsigned := isUnsignedType(returnType)
	var constant, annotationDefault *sema.ConstValue
	switch {
	case metadata.HasConstant.Get(rawFlags):
		if constant, err = c.consts.loadConstant(p, name, c.names, unsigned); err != nil {
			return 0, nil, err
		}
	case isFromAnnotation:
		if annotationDefault, err = c.annotations.loadAnnotationPropertyDefaultValue(p, unsigned, local.names, local.table); err != nil {
			return 0, nil, err
		}
	}
	legacy, err := c.table.PropertyContextReceiverTypes(nil, p)
	if err != nil {
		return 0, nil, err
	}
	contextParameters, err := local.contextParameters(p.ContextParameter, legacy, callableProto{property: p}, kindPropertyGetter, class)
	if err != nil {
		return 0, nil, err
	}
	b := newCallable(sema.CallableProperty, id, st, returnType)
	b.typeParameters = local.types.ownTypeParameters()
	b.signature = sema.Signature{Receiver: receiver, ContextParameters: contextParameters}
	b.annotations = annotations
	for _, a := range [...]struct {
		accessor sema.CallableSymbol
		contract *proto.Contract
	}{{getter, p.GetterContract}, {setter, p.SetterContract}} {
		if a.accessor == 0 || a.contract == nil {
			continue
		}
		accessorSignature, _ := a.accessor.Data().Signature.Get()
		resolved, err := local.loadContract(a.contract, contractOwnerOf(&b.signature, accessorSignature))
		if err != nil {
			return 0, nil, err
		}
		if resolved != nil {
			contracts.insert(a.accessor, resolved)
		}
	}
	b.accessors = &sema.PropertyAccessors{Getter: getter, Setter: setter, BackingField: backingField}
	b.constant = constant
	extras := &CallableExtras{Container: container, ReceiverAnnotations: receiverAnnotations,
		ReturnValueStatus: returnValueStatus(metadata.ReturnValueStatusProperty, flags), IsFromAnnotationClass: isFromAnnotation}
	// FirJvmDeserializationExtension.loadHasBackingFieldFlag.
	if s := p.JvmPropertySignature; s != nil {
		extras.HasBackingField, extras.HasBackingFieldKnown = s.Field != nil, true
	}
	b.extras = extras
	return b.alloc(c), annotationDefault, nil
}

// contextParameters is loadContextParametersTo.
func (c *context) contextParameters(params []proto.ValueParameter, legacy []*proto.Type, callable callableProto, kind callableKind, class *proto.Class) ([]sema.ValueParam, error) {
	if len(params) > 0 {
		return c.valueParameters(params, callable, kind, class, false, nil)
	}
	if len(legacy) == 0 {
		return nil, nil
	}
	out := make([]sema.ValueParam, len(legacy))
	for i, t := range legacy {
		var err error
		if out[i], err = c.legacyContextReceiver(t); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// legacyContextReceiver is loadLegacyContextReceiver.
func (c *context) legacyContextReceiver(t *proto.Type) (sema.ValueParam, error) {
	ty, err := c.types.typ(t)
	if err != nil {
		return sema.ValueParam{}, err
	}
	name := sema.KnownUnderscoreForUnusedVar
	sym := newCallable(sema.CallableValueParameter, c.callableID(name), status(sema.LocalVisibility, sema.Final, 0), ty).alloc(c)
	return sema.ValueParam{Name: name, Type: ty, Symbol: sym}, nil
}

// valueParameters is addValueParametersTo. addDefaultValue forces stub defaults (enum
// constructors); defaults is set for constructors of annotation classes.
func (c *context) valueParameters(params []proto.ValueParameter, callable callableProto, kind callableKind, class *proto.Class,
	addDefaultValue bool, defaults annotationPropertyDefaults) ([]sema.ValueParam, error) {
	if len(params) == 0 {
		return nil, nil
	}
	out := make([]sema.ValueParam, len(params))
	for index := range params {
		vp := &params[index]
		vf := vp.FlagsOrDefault()
		name, err := c.names.name(vp.Name)
		if err != nil {
			return nil, err
		}
		typeProto, err := c.table.ValueParameterType(vp)
		if err != nil {
			return nil, err
		}
		ty, err := c.types.typ(typeProto)
		if err != nil {
			return nil, err
		}
		// loadDefaultValue: the value is only known for annotation parameters.
		hasDefault := addDefaultValue || metadata.DeclaresDefaultValue.Get(vf)
		var defaultValue *sema.ConstValue
		if hasDefault {
			if v := vp.AnnotationParameterDefaultValue; v != nil {
				cv, err := toConstValue(v, c.names)
				if err != nil {
					return nil, err
				}
				defaultValue = &cv
			} else if d, ok := defaults[name]; ok {
				defaultValue = &d
			}
		}
		varargProto, err := c.table.VarargElementType(vp)
		if err != nil {
			return nil, err
		}
		var vararg sema.TypeId
		if varargProto != nil {
			if vararg, err = c.types.typ(varargProto); err != nil {
				return nil, err
			}
		}
		annotations, err := c.annotations.loadValueParameterAnnotations(callable, vp, class, c.names, c.table, kind, index)
		if err != nil {
			return nil, err
		}
		b := newCallable(sema.CallableValueParameter, c.callableID(name), status(sema.LocalVisibility, sema.Final, 0), ty)
		b.annotations = annotations
		b.constant = defaultValue
		out[index] = sema.ValueParam{Name: name, Type: ty, VarargElement: vararg, HasDefault: hasDefault,
			IsCrossinline: metadata.IsCrossinline.Get(vf), IsNoinline: metadata.IsNoinline.Get(vf), Symbol: b.alloc(c)}
	}
	return out, nil
}

// loadConstructor is loadConstructor.
func (c *context) loadConstructor(p *proto.Constructor, class *classInfo, defaults annotationPropertyDefaults) (sema.CallableSymbol, error) {
	flags := p.FlagsOrDefault()
	if !c.hasRelative {
		return 0, fail("constructor outside of a class")
	}
	id := sema.MemberCallableId(class.classID, c.relative.ShortName())
	local, err := c.childForCallable(nil)
	if err != nil {
		return 0, err
	}
	isPrimary := !metadata.IsSecondary.Get(flags)
	args := make([]sema.Projection, len(class.typeParameters))
	for i, t := range class.typeParameters {
		args[i] = sema.InvariantOf(sema.TypeParameterType(t, false))
	}
	classType := sema.ClassType(class.classID, args, false)
	st := status(flagVisibility(flags), sema.Final,
		flag(metadata.IsExpectClass.Get(class.proto.FlagsOrDefault()), sema.StatusExpect)|
			flag(!metadata.IsConstructorWithNonStableParameterNames.Get(flags), sema.StatusHasStableParameterNames)|
			flag(class.isInner, sema.StatusInner))
	var annotationDefaults annotationPropertyDefaults
	if class.isAnnotationClass {
		annotationDefaults = defaults
	}
	valueParameters, err := local.valueParameters(p.ValueParameter, callableProto{constructor: p}, kindOthers, class.proto,
		class.classID == enumID, annotationDefaults)
	if err != nil {
		return 0, err
	}
	annotations, err := c.annotations.loadConstructorAnnotations(p, local.names, local.table)
	if err != nil {
		return 0, err
	}
	legacy, err := c.table.ClassContextReceiverTypes(nil, class.proto)
	if err != nil {
		return 0, err
	}
	var contextParameters []sema.ValueParam
	for _, t := range legacy {
		vp, err := c.legacyContextReceiver(t)
		if err != nil {
			return 0, err
		}
		contextParameters = append(contextParameters, vp)
	}
	b := newCallable(sema.CallableConstructor, id, st, classType)
	b.typeParameters = class.ownTypeParameters
	b.ownsTypeParameters = false
	b.signature = sema.Signature{ContextParameters: contextParameters, ValueParameters: valueParameters}
	b.annotations = annotations
	b.extras = &CallableExtras{ReturnValueStatus: returnValueStatus(metadata.ReturnValueStatusCtor, flags), IsPrimaryConstructor: isPrimary}
	return b.alloc(c), nil
}
