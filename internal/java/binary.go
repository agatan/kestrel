package java

// Port of crates/kestrel_java/src/binary/mod.rs: upstream's impl/classFiles (BinaryJavaClass.kt,
// Methods.kt, Annotations.kt, Other.kt, commonMixins.kt, BinaryJavaClassReader.kt), Kotlin
// project, Apache License 2.0. Reads a classfile.ClassFile instead of driving an ASM
// ClassVisitor, so ASM's visiting order and pseudo access flags are reproduced explicitly.

import (
	"fmt"
	"strings"

	cf "github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/sema"
)

// ASM pseudo access flags (Opcodes.ACC_RECORD, ACC_DEPRECATED), set from attributes.
const (
	accRecord     = 0x10000
	accDeprecated = 0x20000
)

// valhallaMinMajor is the first class file major version of a JVM target where
// isJvmTargetValhallaCompatible holds for preview class files (JDK 28).
const valhallaMinMajor = 72

// asmAccess is the access flags as ASM reports them, attribute-derived pseudo flags merged in.
func asmAccess(flags uint16, synthetic, deprecated bool) uint32 {
	a := uint32(flags)
	if synthetic {
		a |= cf.AccSynthetic
	}
	if deprecated {
		a |= accDeprecated
	}
	return a
}

func isSet(access uint32, flag uint32) bool { return access&flag != 0 }

// binaryModifiers is BinaryJavaModifierListOwner.
func binaryModifiers(access uint32) Modifiers {
	isStatic := isSet(access, cf.AccStatic)
	v := VisPackage
	switch {
	case isSet(access, cf.AccPrivate):
		v = VisPrivate
	case isSet(access, cf.AccProtected):
		v = VisProtectedAndPackage
		if isStatic {
			v = VisProtectedStatic
		}
	case isSet(access, cf.AccPublic):
		v = VisPublic
	}
	return Modifiers{Visibility: v, IsAbstract: isSet(access, cf.AccAbstract), IsStatic: isStatic, IsFinal: isSet(access, cf.AccFinal)}
}

type ownInnerClass struct {
	name   sema.Name
	access uint32
}

// binaryClassHeader is everything about a binary class that needs no other class: what nested
// classes and type construction elsewhere need. Shared process-wide, read-only.
type binaryClassHeader struct {
	classId      sema.ClassId
	internalName string
	// access as ASM reports it, or-ed with the outer class's InnerClasses flags.
	access uint32
	// contextBeforeInnerClasses: class-level annotations map enum class names eagerly in this
	// state.
	contextBeforeInnerClasses resolutionContext
	context                   resolutionContext
	// ownInnerClasses is ownInnerClassNameToAccess, in attribute order.
	ownInnerClasses []ownInnerClass
	shape           *ClassShape
	// directSupertypeIds: superclass and interfaces mapped to class ids (no resolution).
	directSupertypeIds []sema.ClassId
}

func (h *binaryClassHeader) ownInnerClassAccess(name sema.Name) (uint32, bool) {
	for _, ic := range h.ownInnerClasses {
		if ic.name == name {
			return ic.access, true
		}
	}
	return 0, false
}

// isNotTopLevelClass is isNotTopLevelClass.
func isNotTopLevelClass(c *cf.ClassFile) bool {
	for i := range c.InnerClasses {
		ic := &c.InnerClasses[i]
		if ic.InnerClass != c.ThisClass {
			continue
		}
		if !ic.InnerName.Set {
			return true
		}
		if ic.OuterClass.Set && ic.InnerClass == ic.OuterClass.V+"$"+ic.InnerName.V {
			return true
		}
	}
	return false
}

// readHeader is the header part of BinaryJavaClass.visit / visitInnerClass. outer is the outer
// class's header (nil for a top-level class) and innerAccess the flags its InnerClasses give.
func readHeader(c *cf.ClassFile, id sema.ClassId, outer *binaryClassHeader, innerAccess uint32) (*binaryClassHeader, error) {
	access := asmAccess(c.AccessFlags, c.SyntheticAttribute, c.Deprecated)
	if c.RecordComponents != nil {
		access |= accRecord
	}
	var ctx resolutionContext
	if outer != nil {
		access |= innerAccess
		ctx = outer.context.copy()
		ctx.innerShared = true
	}
	var tpNames []sema.Name
	if c.Signature.Set {
		s, err := parseClassSignature(c.Signature.V)
		if err != nil {
			return nil, err
		}
		for _, tp := range s.TypeParameters {
			n := sema.NewName(tp.Name)
			tpNames = append(tpNames, n)
			ctx.addTypeParameter(tp.Name, TypeParameterRef{Owner: TypeParameterOwner{Kind: OwnerClass, Class: id}, Name: n})
		}
	}
	before := ctx.copy()
	ctx.innerShared = true
	var own []ownInnerClass
	for i := range c.InnerClasses {
		ic := &c.InnerClasses[i]
		if isSet(uint32(ic.AccessFlags), cf.AccSynthetic) || !ic.InnerName.Set || !ic.OuterClass.Set {
			continue
		}
		// Entries where full name != outer + $ + inner are treated as top level (e.g.
		// Groovy's `$Trait$FieldHelper`).
		if ic.InnerClass == ic.OuterClass.V+"$"+ic.InnerName.V {
			ctx.addInnerClass(ic.InnerClass, ic.OuterClass.V, ic.InnerName.V)
			if ic.OuterClass.V == c.ThisClass {
				own = append(own, ownInnerClass{ctx.mapInternalNameToClassId(ic.InnerClass).ShortName(), uint32(ic.AccessFlags)})
			}
		}
	}
	var supers []sema.ClassId
	if c.SuperClass.Set {
		supers = append(supers, ctx.mapInternalNameToClassId(c.SuperClass.V))
	}
	for _, i := range c.Interfaces {
		supers = append(supers, ctx.mapInternalNameToClassId(i))
	}
	m := binaryModifiers(access)
	return &binaryClassHeader{
		classId:                   id,
		internalName:              strings.Clone(c.ThisClass),
		access:                    access,
		contextBeforeInnerClasses: before,
		context:                   ctx,
		ownInnerClasses:           own,
		shape:                     &ClassShape{TypeParameters: tpNames, IsStatic: m.IsStatic, IsInterface: isSet(access, cf.AccInterface), Visibility: m.Visibility},
		directSupertypeIds:        supers,
	}, nil
}

type binaryBuilder struct {
	env     BinaryEnv
	classId sema.ClassId
}

func (b *binaryBuilder) inconsistent(format string, args ...any) error {
	return &InconsistentClassFileError{Class: b.classId.String(), Reason: fmt.Sprintf(format, args...)}
}

var emptyAnnotations cf.Annotations

func annotationsOf(a *cf.Annotations) *cf.Annotations {
	if a == nil {
		return &emptyAnnotations
	}
	return a
}

// typeAnnotations calls f with the visible then the invisible type annotations, as ASM visits
// them.
func typeAnnotations(a *cf.Annotations, f func(*cf.TypeAnnotation) error) error {
	for i := range a.VisibleType {
		if err := f(&a.VisibleType[i]); err != nil {
			return err
		}
	}
	for i := range a.InvisibleType {
		if err := f(&a.InvisibleType[i]); err != nil {
			return err
		}
	}
	return nil
}

// buildBinaryClass is BinaryJavaClass: the whole model of one class file.
func buildBinaryClass(env BinaryEnv, c *cf.ClassFile, h *binaryClassHeader, origin Origin, hasOuterClass bool) (*Class, error) {
	b := &binaryBuilder{env: env, classId: h.classId}
	ctx := &h.context
	access := h.access
	classModifiers := binaryModifiers(access)
	isEnum := isSet(access, cf.AccEnum)
	isInterface := isSet(access, cf.AccInterface)
	ann := annotationsOf(c.Annotations)

	// visit(): type parameters and supertypes.
	var rawTPs []rawTypeParameter
	var supertypes []ClassifierType
	if c.Signature.Set {
		s, err := parseClassSignature(c.Signature.V)
		if err != nil {
			return nil, err
		}
		rawTPs = s.TypeParameters
		supertypes = make([]ClassifierType, len(s.Supertypes))
		for i := range s.Supertypes {
			t, err := ctx.resolveClassifierType(env, &s.Supertypes[i])
			if err != nil {
				return nil, err
			}
			supertypes[i] = *t
		}
	} else {
		if c.SuperClass.Set {
			t, err := ctx.plainClassifierType(env, c.SuperClass.V)
			if err != nil {
				return nil, err
			}
			supertypes = append(supertypes, *t)
		}
		for _, i := range c.Interfaces {
			t, err := ctx.plainClassifierType(env, i)
			if err != nil {
				return nil, err
			}
			supertypes = append(supertypes, *t)
		}
	}
	typeParameters, err := b.typeParameters(ctx, rawTPs)
	if err != nil {
		return nil, err
	}

	// visitAnnotation / visitTypeAnnotation (before visitInnerClass: enum names map eagerly in
	// the context without this class's own InnerClasses entries).
	annotations, err := b.annotations(ann, ctx, &h.contextBeforeInnerClasses)
	if err != nil {
		return nil, err
	}
	err = typeAnnotations(ann, func(ta *cf.TypeAnnotation) error {
		a, err := b.annotation(&ta.Annotation, ctx, &h.contextBeforeInnerClasses, true)
		if err != nil {
			return err
		}
		switch {
		case ta.Target.Variant == "Supertype":
			i := int(ta.Target.A)
			if ta.Target.A == 0xFFFF {
				i = 0
			} else {
				i++
			}
			if i >= len(supertypes) {
				return b.inconsistent("type annotation on missing supertype %d", ta.Target.A)
			}
			return b.addAtPath(nil, &supertypes[i], ta.TypePath, a)
		case ta.Target.Variant == "TypeParameter" && ta.Target.TargetType == 0x00:
			i := int(ta.Target.A)
			if i >= len(typeParameters) {
				return b.inconsistent("type annotation on missing type parameter %d", i)
			}
			typeParameters[i].Annotations = append(typeParameters[i].Annotations, a)
		case ta.Target.Variant == "TypeParameterBound" && ta.Target.TargetType == 0x11:
			base, err := b.typeParameterBound(typeParameters, rawTPs, ta.Target.A, ta.Target.B)
			if err != nil {
				return err
			}
			return b.addAtPath(nil, base, ta.TypePath, a)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}

	var permitted []ClassifierType
	for _, p := range c.PermittedSubclasses {
		t, err := ctx.plainClassifierType(env, p)
		if err != nil {
			return nil, err
		}
		permitted = append(permitted, *t)
	}

	var records []RecordComponent
	if c.RecordComponents != nil {
		for i := range *c.RecordComponents {
			rc := &(*c.RecordComponents)[i]
			sig := rc.Descriptor
			if rc.Signature.Set {
				sig = rc.Signature.V
			}
			raw, err := parseFieldType(sig)
			if err != nil {
				return nil, err
			}
			ty, err := ctx.resolve(env, &raw)
			if err != nil {
				return nil, err
			}
			rcAnn := annotationsOf(rc.Annotations)
			// AnnotationsCollectorRecordComponentVisitor accepts type annotations only with the
			// METHOD_FORMAL_PARAMETER sort, which javac never emits for record components.
			err = typeAnnotations(rcAnn, func(ta *cf.TypeAnnotation) error {
				if ta.Target.Variant != "FormalParameter" {
					return nil
				}
				a, err := b.annotation(&ta.Annotation, ctx, ctx, true)
				if err != nil {
					return err
				}
				return b.addAtPath(&ty, nil, ta.TypePath, a)
			})
			if err != nil {
				return nil, err
			}
			as, err := b.annotations(rcAnn, ctx, ctx)
			if err != nil {
				return nil, err
			}
			// TODO upstream: "Read isVararg properly".
			records = append(records, RecordComponent{Name: sema.NewName(rc.Name), Modifiers: binaryModifiers(0), Annotations: as, Type: ty})
		}
	}

	var fields []Field
	for i := range c.Fields {
		f, ok, err := b.field(ctx, &c.Fields[i])
		if err != nil {
			return nil, err
		}
		if ok {
			fields = append(fields, f)
		}
	}

	var methods []Method
	var constructors []Constructor
	info := containingClassInfo{isEnum: isEnum, isInner: hasOuterClass && !classModifiers.IsStatic}
	for i := range c.Methods {
		m := &c.Methods[i]
		ma := asmAccess(m.AccessFlags, m.SyntheticAttribute, m.Deprecated)
		if isSet(ma, cf.AccSynthetic) || isSet(ma, cf.AccBridge) || m.Name == "<clinit>" {
			continue
		}
		// Skip semi-synthetic enum methods.
		if isEnum && ((m.Name == "values" && strings.HasPrefix(m.Descriptor, "()")) ||
			(m.Name == "valueOf" && strings.HasPrefix(m.Descriptor, "(Ljava/lang/String;)"))) {
			continue
		}
		if m.Name == "<init>" {
			owner := TypeParameterOwner{Kind: OwnerConstructor, Class: h.classId, Index: uint32(len(constructors))}
			p, err := b.methodParts(ctx, m, ma, owner, info, true)
			if err != nil {
				return nil, err
			}
			constructors = append(constructors, Constructor{
				Modifiers: binaryModifiers(ma), Annotations: p.annotations, IsDeprecatedInJavadoc: isSet(ma, accDeprecated),
				TypeParameters: p.typeParameters, ValueParameters: p.valueParameters,
			})
		} else {
			owner := TypeParameterOwner{Kind: OwnerMethod, Class: h.classId, Index: uint32(len(methods))}
			p, err := b.methodParts(ctx, m, ma, owner, info, false)
			if err != nil {
				return nil, err
			}
			methods = append(methods, Method{
				Name: sema.NewName(m.Name), Modifiers: binaryModifiers(ma), IsNative: isSet(ma, cf.AccNative),
				Annotations: p.annotations, IsDeprecatedInJavadoc: isSet(ma, accDeprecated),
				TypeParameters: p.typeParameters, ValueParameters: p.valueParameters, ReturnType: p.returnType,
				AnnotationParameterDefaultValue: p.annotationDefault,
			})
		}
	}

	// ACC_SUPER is ACC_IDENTITY (JEP 401) only in a preview class file of a Valhalla-capable
	// JVM target; any other class is an identity class.
	preview := c.MinorVersion == 0xFFFF && c.MajorVersion >= valhallaMinMajor
	isValue := preview && !isInterface && !isSet(access, cf.AccModule) && !isSet(access, cf.AccSuper)

	inner := make([]sema.Name, len(h.ownInnerClasses))
	for i, ic := range h.ownInnerClasses {
		inner[i] = ic.name
	}
	return &Class{
		ClassId: h.classId, Origin: origin, Modifiers: classModifiers, Annotations: annotations,
		IsDeprecatedInJavadoc: isSet(access, accDeprecated), TypeParameters: typeParameters,
		Supertypes: supertypes, InnerClassNames: inner,
		IsInterface: isInterface, IsAnnotationType: isSet(access, cf.AccAnnotation), IsEnum: isEnum,
		IsRecord: isSet(access, accRecord), IsValue: isValue, IsSealed: len(permitted) > 0,
		PermittedTypes: permitted, Methods: methods, Fields: fields, Constructors: constructors,
		RecordComponents: records,
	}, nil
}

type containingClassInfo struct {
	isEnum bool
	// isInner: containingClass.outerClass != null && !containingClass.isStatic.
	isInner bool
}

type methodParts struct {
	annotations       []Annotation
	typeParameters    []TypeParameter
	valueParameters   []ValueParameter
	returnType        Type
	annotationDefault *AnnotationArgument
}

// typeParameters resolves parseTypeParametersDeclaration results in ctx (which has them).
func (b *binaryBuilder) typeParameters(ctx *resolutionContext, raw []rawTypeParameter) ([]TypeParameter, error) {
	if len(raw) == 0 {
		return nil, nil
	}
	out := make([]TypeParameter, len(raw))
	for i := range raw {
		out[i].Name = sema.NewName(raw[i].Name)
		if len(raw[i].Bounds) > 0 {
			out[i].UpperBounds = make([]ClassifierType, len(raw[i].Bounds))
		}
		for j := range raw[i].Bounds {
			t, err := ctx.resolveClassifierType(b.env, &raw[i].Bounds[j])
			if err != nil {
				return nil, err
			}
			out[i].UpperBounds[j] = *t
		}
	}
	return out, nil
}

// typeParameterBound is BinaryJavaAnnotation.computeTypeParameterBound.
func (b *binaryBuilder) typeParameterBound(tps []TypeParameter, raw []rawTypeParameter, typeParameter, bound uint16) (*ClassifierType, error) {
	i := int(typeParameter)
	bi := int(bound)
	if i < len(raw) && raw[i].HasImplicitObjectClassBound {
		bi--
	}
	if i >= len(tps) || bi < 0 || bi >= len(tps[i].UpperBounds) {
		return nil, b.inconsistent("type annotation on missing bound %d of type parameter %d", bound, i)
	}
	return &tps[i].UpperBounds[bi], nil
}

var stepNames = [...]string{"Array", "Nested", "WildcardBound", "TypeArgument"}

// addAtPath is BinaryJavaAnnotation.computeTargetType + adding the annotation, starting at t
// (or, when t is nil, at the classifier type ct). Nested-type steps are skipped (upstream
// TODO); a missing type argument or wildcard bound drops the annotation.
func (b *binaryBuilder) addAtPath(t *Type, ct *ClassifierType, path []cf.TypePathStep, a Annotation) error {
	for _, step := range path {
		switch {
		case step.Kind == 1:
		case step.Kind == 3 && (ct != nil || t.Kind == TypeClassifier):
			if ct == nil {
				ct = t.Classifier
			}
			if int(step.Arg) >= len(ct.TypeArguments) {
				return nil
			}
			t, ct = &ct.TypeArguments[step.Arg], nil
		case step.Kind == 2 && ct == nil && t.Kind == TypeWildcard:
			if t.Bound == nil {
				return nil
			}
			t = t.Bound
		case step.Kind == 0 && ct == nil && t.Kind == TypeArray:
			t = t.Component
		default:
			name := stepNames[step.Kind]
			if step.Kind == 3 {
				name = fmt.Sprintf("TypeArgument(%d)", step.Arg)
			}
			return b.inconsistent("type path step %s does not fit the annotated type", name)
		}
	}
	if ct != nil {
		ct.Annotations = append(ct.Annotations, a)
	} else {
		t.SetAnnotations(append(t.Annotations(), a))
	}
	return nil
}

// annotations are the declaration annotations: visible then invisible.
func (b *binaryBuilder) annotations(a *cf.Annotations, lazy, eager *resolutionContext) ([]Annotation, error) {
	n := len(a.Visible) + len(a.Invisible)
	if n == 0 {
		return nil, nil
	}
	out := make([]Annotation, 0, n)
	for _, list := range [2][]cf.Annotation{a.Visible, a.Invisible} {
		for i := range list {
			an, err := b.annotation(&list[i], lazy, eager, false)
			if err != nil {
				return nil, err
			}
			out = append(out, an)
		}
	}
	return out, nil
}

// annotation is BinaryJavaAnnotation. lazy resolves what upstream resolves on demand (after
// the class was read), eager maps enum class names as visitEnum does at visiting time.
func (b *binaryBuilder) annotation(a *cf.Annotation, lazy, eager *resolutionContext, freshTypeUse bool) (Annotation, error) {
	cl, err := lazy.resolveByInternalName(b.env, descriptorInternalName(a.TypeDescriptor))
	if err != nil {
		return Annotation{}, err
	}
	id := cl.Class
	if cl.Kind == ClassifierUnresolved {
		id = topLevelClassId(cl.Unresolved.String())
	}
	out := Annotation{ClassId: id, IsFreshlySupportedTypeUse: freshTypeUse}
	if len(a.Elements) > 0 {
		out.Arguments = make([]AnnotationArgument, len(a.Elements))
	}
	for i := range a.Elements {
		if out.Arguments[i], err = b.argument(argumentName(a.Elements[i].Name), &a.Elements[i].Value, lazy, eager); err != nil {
			return Annotation{}, err
		}
	}
	return out, nil
}

// argument is BinaryJavaAnnotationVisitor.
func (b *binaryBuilder) argument(name sema.Name, v *cf.ElementValue, lazy, eager *resolutionContext) (AnnotationArgument, error) {
	lit := func(c Constant) AnnotationArgument {
		return AnnotationArgument{Name: name, Value: AnnotationArgumentValue{Kind: ArgLiteral, Literal: &c}}
	}
	switch v.Kind {
	case cf.EVByte:
		return lit(Constant{Kind: ConstByte, I: v.I}), nil
	case cf.EVChar:
		return lit(Constant{Kind: ConstChar, I: v.I}), nil
	case cf.EVDouble:
		return lit(Constant{Kind: ConstDouble, F: v.F}), nil
	case cf.EVFloat:
		return lit(Constant{Kind: ConstFloat, F: v.F}), nil
	case cf.EVInt:
		return lit(Constant{Kind: ConstInt, I: v.I}), nil
	case cf.EVLong:
		return lit(Constant{Kind: ConstLong, I: v.I}), nil
	case cf.EVShort:
		return lit(Constant{Kind: ConstShort, I: v.I}), nil
	case cf.EVBoolean:
		return lit(Constant{Kind: ConstBoolean, I: v.I}), nil
	case cf.EVString:
		return lit(Constant{Kind: ConstString, S: strings.Clone(v.S)}), nil
	case cf.EVEnum:
		// A nested enum of an unrelated class keeps its `$` without InnerClasses
		// information; resolving it could recurse into this very class, so the simple `$`
		// heuristic is used instead (see upstream visitEnum).
		in := descriptorInternalName(v.S)
		id := eager.mapInternalNameToClassId(in)
		if strings.IndexByte(id.String(), '$') >= 0 {
			if h, ok := convertNestedClassInternalNameWithSimpleHeuristic(in); ok {
				id = h
			}
		}
		return AnnotationArgument{Name: name, Value: AnnotationArgumentValue{Kind: ArgEnumValue, EnumClass: id, EntryName: sema.NewName(v.Name)}}, nil
	case cf.EVClass:
		raw, err := parseFieldType(v.S)
		if err != nil {
			return AnnotationArgument{}, err
		}
		t, err := lazy.resolve(b.env, &raw)
		if err != nil {
			return AnnotationArgument{}, err
		}
		return AnnotationArgument{Name: name, Value: AnnotationArgumentValue{Kind: ArgClassObject, ClassObject: &t}}, nil
	case cf.EVAnnotation:
		a, err := b.annotation(v.Annotation, lazy, eager, false)
		if err != nil {
			return AnnotationArgument{}, err
		}
		return AnnotationArgument{Name: name, Value: AnnotationArgumentValue{Kind: ArgAnnotation, Annotation: &a}}, nil
	default:
		elems := make([]AnnotationArgument, len(v.Array))
		for i := range v.Array {
			e, err := b.argument(0, &v.Array[i], lazy, eager)
			if err != nil {
				return AnnotationArgument{}, err
			}
			elems[i] = e
		}
		return AnnotationArgument{Name: name, Value: AnnotationArgumentValue{Kind: ArgArray, Elements: elems}}, nil
	}
}

// field is visitField + AnnotationsCollectorFieldVisitor.
func (b *binaryBuilder) field(ctx *resolutionContext, f *cf.FieldInfo) (Field, bool, error) {
	fa := asmAccess(f.AccessFlags, f.SyntheticAttribute, f.Deprecated)
	if isSet(fa, cf.AccSynthetic) {
		return Field{}, false, nil
	}
	sig := f.Descriptor
	if f.Signature.Set {
		sig = f.Signature.V
	}
	raw, err := parseFieldType(sig)
	if err != nil {
		return Field{}, false, err
	}
	ty, err := ctx.resolve(b.env, &raw)
	if err != nil {
		return Field{}, false, err
	}
	var init *Constant
	if f.ConstantValue != nil {
		v := processValue(f.ConstantValue, &ty)
		init = &v
	}
	fAnn := annotationsOf(f.Annotations)
	annotations, err := b.annotations(fAnn, ctx, ctx)
	if err != nil {
		return Field{}, false, err
	}
	err = typeAnnotations(fAnn, func(ta *cf.TypeAnnotation) error {
		if ta.Target.Variant != "Empty" || ta.Target.TargetType != 0x13 {
			return nil
		}
		a, err := b.annotation(&ta.Annotation, ctx, ctx, true)
		if err != nil {
			return err
		}
		return b.addAtPath(&ty, nil, ta.TypePath, a)
	})
	if err != nil {
		return Field{}, false, err
	}
	return Field{
		Name: sema.NewName(f.Name), Modifiers: binaryModifiers(fa), Annotations: annotations,
		IsDeprecatedInJavadoc: isSet(fa, accDeprecated), IsEnumEntry: isSet(fa, cf.AccEnum), Type: ty,
		InitializerValue: init, HasConstantNotNullInitializer: init != nil,
		// Only constant initializers are encoded in class files.
		HasInitializer: init != nil,
	}, true, nil
}

// methodParts is BinaryJavaMethodBase.create + AnnotationsAndParameterCollectorMethodVisitor.
func (b *binaryBuilder) methodParts(parent *resolutionContext, m *cf.MethodInfo, ma uint32, owner TypeParameterOwner, info containingClassInfo, isConstructor bool) (methodParts, error) {
	env := b.env
	var out methodParts
	isVarargs := isSet(ma, cf.AccVarargs)
	ignore := 0
	if info.isEnum && isConstructor {
		ignore = 2
	} else if isConstructor && info.isInner {
		ignore = 1
	}
	desc, err := parseMethodSignature(m.Descriptor)
	if err != nil {
		return out, err
	}
	inDesc := len(desc.Parameters)
	descCount := max(inDesc-ignore, 0)

	// JVM specs allow disagreements between signature and descriptor (KT-38325): the
	// signature is used unless it has fewer parameters than the descriptor.
	var sig *rawMethodSignature
	if m.Signature.Set {
		s, err := parseMethodSignature(m.Signature.V)
		if err != nil {
			return out, err
		}
		if len(s.Parameters) >= descCount {
			sig = &s
		}
	}
	var paramTypes []Type
	var rawTPs []rawTypeParameter
	resolveAll := func(ctx *resolutionContext, ts []rawType) error {
		paramTypes = make([]Type, len(ts))
		for i := range ts {
			t, err := ctx.resolve(env, &ts[i])
			if err != nil {
				return err
			}
			paramTypes[i] = t
		}
		return nil
	}
	if sig != nil {
		mc := parent.copy()
		for _, tp := range sig.TypeParameters {
			mc.addTypeParameter(tp.Name, TypeParameterRef{Owner: owner, Name: sema.NewName(tp.Name)})
		}
		if out.typeParameters, err = b.typeParameters(&mc, sig.TypeParameters); err != nil {
			return out, err
		}
		if err := resolveAll(&mc, sig.Parameters); err != nil {
			return out, err
		}
		if out.returnType, err = mc.resolve(env, &sig.ReturnType); err != nil {
			return out, err
		}
		rawTPs = sig.TypeParameters
	} else {
		if err := resolveAll(parent, desc.Parameters[min(ignore, len(desc.Parameters)):]); err != nil {
			return out, err
		}
		if out.returnType, err = parent.resolve(env, &desc.ReturnType); err != nil {
			return out, err
		}
	}

	n := len(paramTypes)
	names := make([]sema.Name, n)
	paramAnnotations := make([][]Annotation, n)

	// visitParameter (MethodParameters).
	if m.Parameters != nil {
		for pi, p := range *m.Parameters {
			if !p.Name.Set || pi < ignore {
				continue
			}
			idx := pi - ignore
			if idx >= n {
				return out, b.inconsistent("no parameter with index %d-%d (name=%s) in method %s", pi, ignore, p.Name.V, m.Name)
			}
			names[idx] = sema.NewName(p.Name.V)
		}
	}

	mAnn := annotationsOf(m.Annotations)
	if out.annotations, err = b.annotations(mAnn, parent, parent); err != nil {
		return out, err
	}

	// visitTypeAnnotation.
	err = typeAnnotations(mAnn, func(ta *cf.TypeAnnotation) error {
		hasPath := len(ta.TypePath) > 0
		tg := &ta.Target
		switch {
		case tg.Variant == "Empty" && tg.TargetType == 0x14:
			if isConstructor {
				return nil
			}
			a, err := b.annotation(&ta.Annotation, parent, parent, hasPath)
			if err != nil {
				return err
			}
			return b.addAtPath(&out.returnType, nil, ta.TypePath, a)
		case tg.Variant == "TypeParameter" && tg.TargetType == 0x01:
			a, err := b.annotation(&ta.Annotation, parent, parent, true)
			if err != nil {
				return err
			}
			i := int(tg.A)
			if i >= len(out.typeParameters) {
				return b.inconsistent("type annotation on missing type parameter %d of %s", i, m.Name)
			}
			out.typeParameters[i].Annotations = append(out.typeParameters[i].Annotations, a)
		case tg.Variant == "FormalParameter":
			a, err := b.annotation(&ta.Annotation, parent, parent, hasPath)
			if err != nil {
				return err
			}
			i := int(tg.A)
			if i >= n {
				return b.inconsistent("type annotation on missing parameter %d of %s", i, m.Name)
			}
			return b.addAtPath(&paramTypes[i], nil, ta.TypePath, a)
		case tg.Variant == "TypeParameterBound" && tg.TargetType == 0x12:
			a, err := b.annotation(&ta.Annotation, parent, parent, true)
			if err != nil {
				return err
			}
			base, err := b.typeParameterBound(out.typeParameters, rawTPs, tg.A, tg.B)
			if err != nil {
				return err
			}
			return b.addAtPath(nil, base, ta.TypePath, a)
		}
		return nil
	})
	if err != nil {
		return out, err
	}

	// visitParameterAnnotation: the attribute's numbering may omit leading synthetic or
	// mandated parameters; align its end with the descriptor's.
	for _, list := range [2]*[][]cf.Annotation{m.VisibleParameterAnnotations, m.InvisibleParameterAnnotations} {
		if list == nil {
			continue
		}
		count := len(*list)
		for parameter, as := range *list {
			idx := parameter + inDesc - count - ignore
			if idx < 0 {
				continue
			}
			for i := range as {
				a, err := b.annotation(&as[i], parent, parent, false)
				if err != nil {
					return out, err
				}
				if idx >= n {
					return out, b.inconsistent("parameter annotation on missing parameter %d of %s", idx, m.Name)
				}
				paramAnnotations[idx] = append(paramAnnotations[idx], a)
			}
		}
	}

	if m.AnnotationDefault != nil && !isConstructor {
		a, err := b.argument(0, m.AnnotationDefault, parent, parent)
		if err != nil {
			return out, err
		}
		out.annotationDefault = &a
	}

	if n > 0 {
		out.valueParameters = make([]ValueParameter, n)
	}
	for i := range n {
		out.valueParameters[i] = ValueParameter{Name: names[i], Annotations: paramAnnotations[i], Type: paramTypes[i], IsVararg: isVarargs && i == n-1}
	}
	return out, nil
}

// descriptorInternalName is Type.getType(desc).internalName for an object descriptor.
func descriptorInternalName(d string) string {
	if len(d) >= 2 && d[0] == 'L' && d[len(d)-1] == ';' {
		return d[1 : len(d)-1]
	}
	return d
}

// argumentName is PlainJavaAnnotationArgument.name: invalid identifiers become null.
func argumentName(name string) sema.Name {
	if IsValidIdentifier(name) {
		return sema.NewName(name)
	}
	return 0
}

// processValue is BinaryJavaClass.processValue: int-like constants come as Int; only boolean
// and char fields get their own representation (byte/short constants stay Int).
func processValue(v *cf.Constant, t *Type) Constant {
	switch v.Kind {
	case cf.ConstInteger:
		if t.Kind == TypePrimitive {
			switch t.Primitive {
			case PrimBoolean:
				if v.I == 0 || v.I == 1 {
					return Constant{Kind: ConstBoolean, I: v.I}
				}
			case PrimChar:
				return Constant{Kind: ConstChar, I: int64(uint16(v.I))}
			}
		}
		return Constant{Kind: ConstInt, I: int64(int32(v.I))}
	case cf.ConstFloat:
		return Constant{Kind: ConstFloat, F: v.F}
	case cf.ConstLong:
		return Constant{Kind: ConstLong, I: v.I}
	case cf.ConstDouble:
		return Constant{Kind: ConstDouble, F: v.F}
	default:
		return Constant{Kind: ConstString, S: strings.Clone(v.S)}
	}
}
