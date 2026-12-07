package library

// Port of JvmBinaryAnnotationDeserializer.kt and AnnotationsLoader.kt, the member signature
// helpers of core/metadata.jvm (JvmProtoBufUtil.getJvm*Signature) and
// core/deserialization.common.jvm (MemberSignature, getPropertySignature) via
// crates/kestrel_resolve/src/library/jvm_annotations.rs. The class file is visited once into maps
// (binaryClassAnnotations) instead of being re-read with ASM visitors.

import (
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// binaryClassAnnotations is everything FIR reads from a Kotlin class file besides @Metadata:
// class and member annotations by MemberSignature, annotation method default values, @Throws
// from Exceptions attributes (loadMemberAnnotations + loadMemberThrowsAnnotations +
// loadClassAnnotations), and field initializers for FirJvmConstDeserializer. It is read-only
// once built.
type binaryClassAnnotations struct {
	classAnnotations   []sema.AnnotationValue
	member             map[string][]sema.AnnotationValue
	annotationDefaults map[string]sema.ConstValue
	throws             map[string]sema.AnnotationValue
	fieldConstants     map[sema.Name]fieldConstantEntry
}

// containerCheck answers SpecialJvmAnnotations.isAnnotatedWithContainerMetaAnnotation for the
// class file of a class id (looked up next to the class being read).
type containerCheck func(sema.ClassId) (bool, error)

var throwsID = sema.ParseClassId("kotlin/jvm/Throws")

func allAnnotations(a *classfile.Annotations) [2][]classfile.Annotation {
	if a == nil {
		return [2][]classfile.Annotation{}
	}
	return [2][]classfile.Annotation{a.Visible, a.Invisible}
}

func readBinaryClassAnnotations(class *classfile.ClassFile, isContainer containerCheck) (*binaryClassAnnotations, error) {
	l := &annotationsLoader{inner: newInnerClassesInfo(class.InnerClasses), isContainer: isContainer}
	out := &binaryClassAnnotations{member: map[string][]sema.AnnotationValue{}, annotationDefaults: map[string]sema.ConstValue{},
		throws: map[string]sema.AnnotationValue{}, fieldConstants: map[sema.Name]fieldConstantEntry{}}
	var err error
	for _, list := range allAnnotations(class.Annotations) {
		for i := range list {
			if out.classAnnotations, err = l.loadAnnotationIfNotSpecial(&list[i], out.classAnnotations); err != nil {
				return nil, err
			}
		}
	}
	for fi := range class.Fields {
		f := &class.Fields[fi]
		var result []sema.AnnotationValue
		for _, list := range allAnnotations(f.Annotations) {
			for i := range list {
				if result, err = l.loadAnnotationIfNotSpecial(&list[i], result); err != nil {
					return nil, err
				}
			}
		}
		if len(result) > 0 {
			out.member[fieldSignature(f.Name, f.Descriptor)] = result
		}
		if c := f.ConstantValue; c != nil {
			var v fieldConstant
			switch c.Kind {
			case classfile.ConstInteger:
				v = fieldConstant{kind: fieldInt, i: c.I}
			case classfile.ConstFloat:
				v = fieldConstant{kind: fieldFloat, f: c.F}
			case classfile.ConstLong:
				v = fieldConstant{kind: fieldLong, i: c.I}
			case classfile.ConstDouble:
				v = fieldConstant{kind: fieldDouble, f: c.F}
			default:
				v = fieldConstant{kind: fieldString, s: strings.Clone(c.S)}
			}
			out.fieldConstants[sema.NewName(f.Name)] = fieldConstantEntry{strings.Clone(f.Descriptor), v}
		}
	}
	for mi := range class.Methods {
		m := &class.Methods[mi]
		sig := m.Name + m.Descriptor
		if len(m.Exceptions) > 0 {
			exceptions := make([]sema.ConstValue, len(m.Exceptions))
			for i, e := range m.Exceptions {
				exceptions[i] = classLiteral(l.inner.resolveNameByInternalName(e))
			}
			out.throws[sig] = sema.AnnotationValue{ClassId: throwsID, Arguments: []sema.AnnotationArgument{
				{Name: sema.NewName("exceptionClasses"), Value: sema.ConstValue{Kind: sema.ConstArray, Array: exceptions}}}}
		}
		if d := m.AnnotationDefault; d != nil {
			// loadAnnotationMethodDefaultValue (visitNullNames = true).
			v, ok, err := l.element(d)
			if err != nil {
				return nil, err
			}
			if ok {
				out.annotationDefaults[sig] = v
			}
		}
		var result []sema.AnnotationValue
		for _, list := range allAnnotations(m.Annotations) {
			for i := range list {
				if result, err = l.loadAnnotationIfNotSpecial(&list[i], result); err != nil {
					return nil, err
				}
			}
		}
		if len(result) > 0 {
			out.member[sig] = result
		}
		if m.VisibleParameterAnnotations == nil && m.InvisibleParameterAnnotations == nil {
			continue
		}
		ms, err := classfile.ParseMethodSignature(m.Descriptor)
		if err != nil {
			return nil, err
		}
		parameterCount := len(ms.Parameters)
		for _, lists := range [2]*[][]classfile.Annotation{m.VisibleParameterAnnotations, m.InvisibleParameterAnnotations} {
			if lists == nil {
				continue
			}
			// ASM: parameter + methodParamCount - annotableParameterCount.
			shift := parameterCount - len(*lists)
			if shift < 0 {
				return nil, fail("%d parameter annotation lists for %d parameters in %s", len(*lists), parameterCount, sig)
			}
			for i, as := range *lists {
				paramSig := sig + "@" + strconv.Itoa(i+shift)
				result := out.member[paramSig]
				for k := range as {
					if result, err = l.loadAnnotationIfNotSpecial(&as[k], result); err != nil {
						return nil, err
					}
				}
				out.member[paramSig] = result
			}
		}
	}
	return out, nil
}

// memberAnnotations are shared: the slice is clipped so that appending copies.
func (b *binaryClassAnnotations) memberAnnotations(sig string) []sema.AnnotationValue {
	return slices.Clip(b.member[sig])
}

// annotationsLoader is AnnotationsLoader.
type annotationsLoader struct {
	inner       innerClassesInfo
	isContainer containerCheck
}

func (l *annotationsLoader) descClassID(desc string) (sema.ClassId, error) {
	id, ok := l.inner.resolveNameByDesc(desc)
	if !ok {
		return 0, fail("Not a JVM descriptor: %s", desc)
	}
	return id, nil
}

// loadAnnotationIfNotSpecial is loadAnnotationIfNotSpecial.
func (l *annotationsLoader) loadAnnotationIfNotSpecial(a *classfile.Annotation, result []sema.AnnotationValue) ([]sema.AnnotationValue, error) {
	id, err := l.descClassID(a.TypeDescriptor)
	if err != nil {
		return nil, err
	}
	if isSpecialAnnotation(id) {
		return result, nil
	}
	return l.loadAnnotation(id, a, result)
}

// isImplicitRepeatableContainer is isImplicitRepeatableContainer.
func (l *annotationsLoader) isImplicitRepeatableContainer(id sema.ClassId) (bool, error) {
	if _, nested := id.Outer(); !nested || id.ShortName().String() != repeatableAnnotationContainerName {
		return false, nil
	}
	return l.isContainer(id)
}

// loadAnnotation is loadAnnotation.
func (l *annotationsLoader) loadAnnotation(id sema.ClassId, a *classfile.Annotation, result []sema.AnnotationValue) ([]sema.AnnotationValue, error) {
	implicitContainer, err := l.isImplicitRepeatableContainer(id)
	if err != nil {
		return nil, err
	}
	var args []sema.AnnotationArgument
	for i := range a.Elements {
		e := &a.Elements[i]
		name := sema.NewName(e.Name)
		v, ok, err := l.element(&e.Value)
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		if implicitContainer && name.String() == "value" {
			if v.Kind == sema.ConstArray {
				for _, item := range v.Array {
					if item.Kind == sema.ConstAnnotation {
						result = append(result, *item.Annotation)
					}
				}
			}
			continue
		}
		args = putArgument(args, name, v)
	}
	repeatable, err := l.isRepeatableWithImplicitContainer(id, args)
	if err != nil {
		return nil, err
	}
	if repeatable || implicitContainer {
		return result, nil
	}
	return append(result, sema.AnnotationValue{ClassId: id, Arguments: args}), nil
}

var repeatableID = sema.ParseClassId("java/lang/annotation/Repeatable")

// isRepeatableWithImplicitContainer is isRepeatableWithImplicitContainer.
func (l *annotationsLoader) isRepeatableWithImplicitContainer(id sema.ClassId, args []sema.AnnotationArgument) (bool, error) {
	if id != repeatableID {
		return false, nil
	}
	for _, a := range args {
		if a.Name.String() != "value" {
			continue
		}
		if a.Value.Kind != sema.ConstClass || a.Value.Type.Kind() != sema.KClass {
			return false, nil
		}
		return l.isImplicitRepeatableContainer(a.Value.Type.ClassId())
	}
	return false, nil
}

// element is one annotation argument (AnnotationsLoaderVisitorImpl); ok false when FIR drops
// it (class literals of local classes).
func (l *annotationsLoader) element(v *classfile.ElementValue) (sema.ConstValue, bool, error) {
	switch v.Kind {
	case classfile.EVByte:
		return intConst(sema.ConstByte, int64(int8(v.I))), true, nil
	case classfile.EVChar:
		return intConst(sema.ConstChar, int64(uint16(v.I))), true, nil
	case classfile.EVDouble:
		return sema.ConstValue{Kind: sema.ConstDouble, F: v.F}, true, nil
	case classfile.EVFloat:
		return sema.ConstValue{Kind: sema.ConstFloat, F: v.F}, true, nil
	case classfile.EVInt:
		return intConst(sema.ConstInt, int64(int32(v.I))), true, nil
	case classfile.EVLong:
		return intConst(sema.ConstLong, v.I), true, nil
	case classfile.EVShort:
		return intConst(sema.ConstShort, int64(int16(v.I))), true, nil
	case classfile.EVBoolean:
		b := int64(0)
		if v.I != 0 {
			b = 1
		}
		return intConst(sema.ConstBool, b), true, nil
	case classfile.EVString:
		return sema.ConstValue{Kind: sema.ConstString, S: strings.Clone(v.S)}, true, nil
	case classfile.EVEnum:
		id, err := l.descClassID(v.S)
		if err != nil {
			return sema.ConstValue{}, false, err
		}
		return sema.ConstValue{Kind: sema.ConstEnum, Class: id, Name: sema.NewName(v.Name)}, true, nil
	case classfile.EVClass:
		id, ok := l.inner.resolveKotlinNameByType(v.S)
		if !ok {
			return sema.ConstValue{}, false, fail("unsupported class literal descriptor %s", v.S)
		}
		if id.IsLocal() {
			return sema.ConstValue{}, false, nil
		}
		return classLiteral(id), true, nil
	case classfile.EVAnnotation:
		// Nested annotations are loaded with loadAnnotation (special ones included) and must
		// produce exactly one annotation (list.single()).
		id, err := l.descClassID(v.Annotation.TypeDescriptor)
		if err != nil {
			return sema.ConstValue{}, false, err
		}
		list, err := l.loadAnnotation(id, v.Annotation, nil)
		if err != nil {
			return sema.ConstValue{}, false, err
		}
		if len(list) != 1 {
			return sema.ConstValue{}, false, fail("nested annotation %s produced %d annotations", id, len(list))
		}
		return sema.ConstValue{Kind: sema.ConstAnnotation, Annotation: &list[0]}, true, nil
	case classfile.EVArray:
		items := make([]sema.ConstValue, 0, len(v.Array))
		for i := range v.Array {
			e, ok, err := l.element(&v.Array[i])
			if err != nil {
				return sema.ConstValue{}, false, err
			}
			if ok {
				items = append(items, e)
			}
		}
		return sema.ConstValue{Kind: sema.ConstArray, Array: items}, true, nil
	}
	return sema.ConstValue{}, false, fail("annotation element of unknown kind %d", v.Kind)
}

// fieldSignature is MemberSignature.fromFieldNameAndDesc.
func fieldSignature(name, desc string) string { return name + "#" + desc }

// mapTypeDefault is JvmProtoBufUtil.mapTypeDefault ("" with ok false: not a class type).
func mapTypeDefault(t *proto.Type, n *names) (string, bool, error) {
	if !t.ClassName.Set {
		return "", false, nil
	}
	s, err := n.qualifiedClassName(t.ClassName.V)
	if err != nil {
		return "", false, err
	}
	return mapClass(s), true, nil
}

func methodSignatureFrom(sig *proto.JvmMethodSignature, n *names) (string, error) {
	name, err := n.str(sig.Name.V)
	if err != nil {
		return "", err
	}
	desc, err := n.str(sig.Desc.V)
	if err != nil {
		return "", err
	}
	return name + desc, nil
}

// jvmMethodSignature is JvmProtoBufUtil.getJvmMethodSignature.
func jvmMethodSignature(f *proto.Function, n *names, table *metadata.TypeTable) (string, bool, error) {
	sig := f.JvmMethodSignature
	nameIndex := f.Name
	if sig != nil && sig.Name.Set {
		nameIndex = sig.Name.V
	}
	name, err := n.str(nameIndex)
	if err != nil {
		return "", false, err
	}
	if sig != nil && sig.Desc.Set {
		desc, err := n.str(sig.Desc.V)
		return name + desc, err == nil, err
	}
	var b strings.Builder
	b.WriteString(name)
	b.WriteByte('(')
	receiver, err := table.FunctionReceiverType(f)
	if err != nil {
		return "", false, err
	}
	types := make([]*proto.Type, 0, len(f.ValueParameter)+1)
	if receiver != nil {
		types = append(types, receiver)
	}
	for i := range f.ValueParameter {
		t, err := table.ValueParameterType(&f.ValueParameter[i])
		if err != nil {
			return "", false, err
		}
		types = append(types, t)
	}
	for _, t := range types {
		d, ok, err := mapTypeDefault(t, n)
		if err != nil || !ok {
			return "", false, err
		}
		b.WriteString(d)
	}
	b.WriteByte(')')
	rt, err := table.FunctionReturnType(f)
	if err != nil {
		return "", false, err
	}
	d, ok, err := mapTypeDefault(rt, n)
	if err != nil || !ok {
		return "", false, err
	}
	b.WriteString(d)
	return b.String(), true, nil
}

// jvmConstructorSignature is JvmProtoBufUtil.getJvmConstructorSignature.
func jvmConstructorSignature(c *proto.Constructor, n *names, table *metadata.TypeTable) (string, bool, error) {
	sig := c.JvmConstructorSignature
	name := "<init>"
	if sig != nil && sig.Name.Set {
		s, err := n.str(sig.Name.V)
		if err != nil {
			return "", false, err
		}
		name = s
	}
	if sig != nil && sig.Desc.Set {
		desc, err := n.str(sig.Desc.V)
		return name + desc, err == nil, err
	}
	var b strings.Builder
	b.WriteString(name)
	b.WriteByte('(')
	for i := range c.ValueParameter {
		t, err := table.ValueParameterType(&c.ValueParameter[i])
		if err != nil {
			return "", false, err
		}
		d, ok, err := mapTypeDefault(t, n)
		if err != nil || !ok {
			return "", false, err
		}
		b.WriteString(d)
	}
	b.WriteString(")V")
	return b.String(), true, nil
}

// propertyFieldSignature is getPropertySignature(field = true, requireHasFieldFlagForField)
// via JvmProtoBufUtil.getJvmFieldSignature.
func propertyFieldSignature(p *proto.Property, n *names, table *metadata.TypeTable, requireHasField bool) (string, bool, error) {
	sig := p.JvmPropertySignature
	if sig == nil {
		return "", false, nil
	}
	field := sig.Field
	if field == nil && requireHasField {
		return "", false, nil
	}
	nameIndex := p.Name
	if field != nil && field.Name.Set {
		nameIndex = field.Name.V
	}
	name, err := n.str(nameIndex)
	if err != nil {
		return "", false, err
	}
	var desc string
	if field != nil && field.Desc.Set {
		if desc, err = n.str(field.Desc.V); err != nil {
			return "", false, err
		}
	} else {
		rt, err := table.PropertyReturnType(p)
		if err != nil {
			return "", false, err
		}
		d, ok, err := mapTypeDefault(rt, n)
		if err != nil || !ok {
			return "", false, err
		}
		desc = d
	}
	return fieldSignature(name, desc), true, nil
}

// propertySyntheticSignature is getPropertySignature(synthetic = true): the $annotations
// method.
func propertySyntheticSignature(p *proto.Property, n *names) (string, bool, error) {
	if p.JvmPropertySignature == nil || p.JvmPropertySignature.SyntheticMethod == nil {
		return "", false, nil
	}
	s, err := methodSignatureFrom(p.JvmPropertySignature.SyntheticMethod, n)
	return s, err == nil, err
}

// callableSignature is getCallableSignature.
func callableSignature(callable callableProto, n *names, table *metadata.TypeTable, kind callableKind) (string, bool, error) {
	switch {
	case callable.constructor != nil:
		return jvmConstructorSignature(callable.constructor, n, table)
	case callable.function != nil:
		return jvmMethodSignature(callable.function, n, table)
	}
	sig := callable.property.JvmPropertySignature
	if sig == nil {
		return "", false, nil
	}
	var m *proto.JvmMethodSignature
	switch kind {
	case kindPropertyGetter:
		m = sig.Getter
	case kindPropertySetter:
		m = sig.Setter
	}
	if m == nil {
		return "", false, nil
	}
	s, err := methodSignatureFrom(m, n)
	return s, err == nil, err
}

func noAnnotationsInBytecode(flags int32) bool { return !metadata.HasAnnotations.Get(flags) }

// jvmBinaryAnnotationDeserializer is JvmBinaryAnnotationDeserializer.
type jvmBinaryAnnotationDeserializer struct {
	info *binaryClassAnnotations
	// inherited is inheritAnnotationInfo: a companion object sees its outer class's member
	// annotations, which win over its own (putAll).
	inherited *binaryClassAnnotations
	// defaultImpls is annotationInfoForDefaultImpls (read for interfaces only).
	defaultImpls *binaryClassAnnotations
	// annotationsInMetadata is LanguageFeature.AnnotationsInMetadata.
	annotationsInMetadata bool
}

func (d *jvmBinaryAnnotationDeserializer) guarded(as []proto.Annotation, n *names) ([]sema.AnnotationValue, bool, error) {
	return loadAnnotationsFromMetadataGuarded(d.annotationsInMetadata, as, n)
}

// find is findJvmBinaryClassAndLoadMemberAnnotations.
func (d *jvmBinaryAnnotationDeserializer) find(sig string, searchInDefaultImpls bool) []sema.AnnotationValue {
	if searchInDefaultImpls {
		if d.defaultImpls == nil {
			return nil
		}
		return d.defaultImpls.memberAnnotations(sig)
	}
	if d.inherited != nil {
		if a, ok := d.inherited.member[sig]; ok {
			return slices.Clip(a)
		}
	}
	return d.info.memberAnnotations(sig)
}

// loadAnnotationsWithThrows is loadAnnotationsWithThrows.
func (d *jvmBinaryAnnotationDeserializer) loadAnnotationsWithThrows(protos []proto.Annotation, n *names, flags int32, sig string, hasSig bool) ([]sema.AnnotationValue, error) {
	annotations, ok, err := d.guarded(protos, n)
	if err != nil {
		return nil, err
	}
	if !ok && !noAnnotationsInBytecode(flags) && hasSig {
		annotations = d.find(sig, false)
	}
	if hasSig {
		if throws, ok := d.info.throws[sig]; ok {
			annotations = append(slices.Clip(annotations), throws)
		}
	}
	return annotations, nil
}

// jvmParameterIndexShift is computeJvmParameterIndexShift.
func jvmParameterIndexShift(class *proto.Class, callable callableProto) (int, error) {
	switch {
	case callable.function != nil:
		if hasReceiverFunction(callable.function) {
			return 1, nil
		}
		return 0, nil
	case callable.property != nil:
		if hasReceiverProperty(callable.property) {
			return 1, nil
		}
		return 0, nil
	}
	if class == nil {
		return 0, fail("Constructor call without information about enclosing Class")
	}
	flags := class.FlagsOrDefault()
	if k, ok := metadata.ClassKindOf(flags); ok && k == proto.ClassKindEnumClass {
		return 2, nil
	}
	if metadata.IsInner.Get(flags) {
		return 1, nil
	}
	return 0, nil
}

func (d *jvmBinaryAnnotationDeserializer) loadClassAnnotations(c *proto.Class, n *names) ([]sema.AnnotationValue, error) {
	if a, ok, err := d.guarded(c.Annotation, n); err != nil || ok {
		return a, err
	}
	// HAS_ANNOTATIONS is wrong for old-syntax inline classes (@JvmInline added by the
	// backend), so the shortcut is disabled for value classes.
	flags := c.FlagsOrDefault()
	if !metadata.IsValueClass.Get(flags) && noAnnotationsInBytecode(flags) {
		return nil, nil
	}
	return slices.Clip(d.info.classAnnotations), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadTypeAliasAnnotations(a *proto.TypeAlias, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(a.Annotation, n)
}

func (d *jvmBinaryAnnotationDeserializer) loadFunctionAnnotations(f *proto.Function, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	sig, ok, err := callableSignature(callableProto{function: f}, n, table, kindOthers)
	if err != nil {
		return nil, err
	}
	return d.loadAnnotationsWithThrows(f.Annotation, n, f.FlagsOrDefault(), sig, ok)
}

func (d *jvmBinaryAnnotationDeserializer) loadPropertyAnnotations(p *proto.Property, containingClass *proto.Class, n *names, _ *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	if a, ok, err := d.guarded(p.Annotation, n); err != nil || ok {
		return a, err
	}
	if noAnnotationsInBytecode(p.FlagsOrDefault()) {
		return nil, nil
	}
	sig, ok, err := propertySyntheticSignature(p, n)
	if err != nil || !ok {
		return nil, err
	}
	classIsInterface, allCompatibilityMode := false, true
	if containingClass != nil {
		k, kok := metadata.ClassKindOf(containingClass.FlagsOrDefault())
		classIsInterface = kok && k == proto.ClassKindInterface
		if containingClass.JvmClassFlags.Set {
			allCompatibilityMode = metadata.IsCompiledInCompatibilityMode.Get(containingClass.JvmClassFlags.V)
		}
	}
	return d.find(sig, classIsInterface && allCompatibilityMode), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadPropertyBackingFieldAnnotations(p *proto.Property, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	sig, ok, err := propertyFieldSignature(p, n, table, true)
	if err != nil || !ok || strings.Contains(sig, delegatedPropertyNameSuffix) {
		return nil, err
	}
	if a, ok, err := d.guarded(p.BackingFieldAnnotation, n); err != nil || ok {
		return a, err
	}
	if noAnnotationsInBytecode(p.FlagsOrDefault()) {
		return nil, nil
	}
	return d.find(sig, false), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadPropertyDelegatedFieldAnnotations(p *proto.Property, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	sig, ok, err := propertyFieldSignature(p, n, table, true)
	if err != nil || !ok || !strings.Contains(sig, delegatedPropertyNameSuffix) {
		return nil, err
	}
	if a, ok, err := d.guarded(p.DelegateFieldAnnotation, n); err != nil || ok {
		return a, err
	}
	if noAnnotationsInBytecode(p.FlagsOrDefault()) {
		return nil, nil
	}
	return d.find(sig, false), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadPropertyGetterAnnotations(p *proto.Property, n *names, table *metadata.TypeTable, getterFlags int32) ([]sema.AnnotationValue, error) {
	sig, ok, err := callableSignature(callableProto{property: p}, n, table, kindPropertyGetter)
	if err != nil {
		return nil, err
	}
	return d.loadAnnotationsWithThrows(p.GetterAnnotation, n, getterFlags, sig, ok)
}

func (d *jvmBinaryAnnotationDeserializer) loadPropertySetterAnnotations(p *proto.Property, n *names, table *metadata.TypeTable, setterFlags int32) ([]sema.AnnotationValue, error) {
	sig, ok, err := callableSignature(callableProto{property: p}, n, table, kindPropertySetter)
	if err != nil {
		return nil, err
	}
	return d.loadAnnotationsWithThrows(p.SetterAnnotation, n, setterFlags, sig, ok)
}

func (d *jvmBinaryAnnotationDeserializer) loadConstructorAnnotations(c *proto.Constructor, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	sig, ok, err := callableSignature(callableProto{constructor: c}, n, table, kindOthers)
	if err != nil {
		return nil, err
	}
	return d.loadAnnotationsWithThrows(c.Annotation, n, c.FlagsOrDefault(), sig, ok)
}

func (d *jvmBinaryAnnotationDeserializer) loadValueParameterAnnotations(callable callableProto, parameter *proto.ValueParameter, class *proto.Class, n *names,
	table *metadata.TypeTable, kind callableKind, parameterIndex int) ([]sema.AnnotationValue, error) {
	if a, ok, err := d.guarded(parameter.Annotation, n); err != nil || ok {
		return a, err
	}
	if noAnnotationsInBytecode(parameter.FlagsOrDefault()) {
		return nil, nil
	}
	method, ok, err := callableSignature(callable, n, table, kind)
	if err != nil || !ok {
		return nil, err
	}
	shift, err := jvmParameterIndexShift(class, callable)
	if err != nil {
		return nil, err
	}
	return d.find(method+"@"+strconv.Itoa(parameterIndex+shift), false), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadEnumEntryAnnotations(class sema.ClassId, entry *proto.EnumEntry, n *names) ([]sema.AnnotationValue, error) {
	if a, ok, err := d.guarded(entry.Annotation, n); err != nil || ok {
		return a, err
	}
	name, err := n.str(entry.Name.V)
	if err != nil {
		return nil, err
	}
	return d.find(fieldSignature(name, mapClass(class.String())), false), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadExtensionReceiverParameterAnnotations(callable callableProto, n *names, table *metadata.TypeTable, kind callableKind) ([]sema.AnnotationValue, error) {
	var fromMetadata []proto.Annotation
	switch {
	case callable.function != nil:
		fromMetadata = callable.function.ExtensionReceiverAnnotation
	case callable.property != nil:
		fromMetadata = callable.property.ExtensionReceiverAnnotation
	}
	if a, ok, err := d.guarded(fromMetadata, n); err != nil || ok {
		return a, err
	}
	method, ok, err := callableSignature(callable, n, table, kind)
	if err != nil || !ok {
		return nil, err
	}
	return d.find(method+"@0", false), nil
}

func (d *jvmBinaryAnnotationDeserializer) loadAnnotationPropertyDefaultValue(p *proto.Property, expectedUnsigned bool, n *names, table *metadata.TypeTable) (*sema.ConstValue, error) {
	sig, ok, err := callableSignature(callableProto{property: p}, n, table, kindPropertyGetter)
	if err != nil || !ok {
		return nil, err
	}
	v, ok := d.info.annotationDefaults[sig]
	if !ok {
		return nil, nil
	}
	// createConstantIfAny(unsigned = true) for signed literals of unsigned properties.
	if expectedUnsigned {
		switch v.Kind {
		case sema.ConstByte:
			v = intConst(sema.ConstUByte, int64(uint8(v.I)))
		case sema.ConstShort:
			v = intConst(sema.ConstUShort, int64(uint16(v.I)))
		case sema.ConstInt:
			v = intConst(sema.ConstUInt, int64(uint32(v.I)))
		case sema.ConstLong:
			v = intConst(sema.ConstULong, v.I)
		}
	}
	return &v, nil
}

func (d *jvmBinaryAnnotationDeserializer) loadTypeAnnotations(t *proto.Type, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(t.Annotation, n)
}

func (d *jvmBinaryAnnotationDeserializer) loadTypeParameterAnnotations(tp *proto.TypeParameter, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(tp.Annotation, n)
}

func (d *jvmBinaryAnnotationDeserializer) inheritableMemberAnnotations() *binaryClassAnnotations {
	return d.info
}
