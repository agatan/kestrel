package firjava

// Port of javaAnnotationsMapping.kt and the constant conversion of JavaUtils.kt
// (createConstantIfAny, createConstantOrError) via crates/kestrel_resolve/src/java/annotations.rs.
// Annotations are converted to resolved AnnotationValues directly (FIR builds lazily resolved
// annotation calls). java.lang.annotation.Target/Retention/Documented and java.lang.Deprecated
// become their Kotlin counterparts with mapped arguments; @Target of Java and Kotlin on the same
// Java annotation class are merged.

import (
	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/sema"
)

var (
	javaTargetID        = cid("java/lang/annotation/Target")
	javaRetentionID     = cid("java/lang/annotation/Retention")
	javaDocumentedID    = cid("java/lang/annotation/Documented")
	javaDeprecatedID    = cid("java/lang/Deprecated")
	targetID            = cid("kotlin/annotation/Target")
	retentionID         = cid("kotlin/annotation/Retention")
	mustBeDocumentedID  = cid("kotlin/annotation/MustBeDocumented")
	deprecatedID        = cid("kotlin/Deprecated")
	annotationTargetID  = cid("kotlin/annotation/AnnotationTarget")
	annotationRetention = cid("kotlin/annotation/AnnotationRetention")
	metadataID          = cid("kotlin/Metadata")
	nameValue           = sema.NewName("value")
	nameMessage         = sema.NewName("message")
	nameAllowedTargets  = sema.NewName("allowedTargets")
)

// mappedAnnotationClassId is the lookup tag of a converted Java annotation (buildFirAnnotation).
func mappedAnnotationClassId(id sema.ClassId) sema.ClassId {
	switch id {
	case javaTargetID:
		return targetID
	case javaRetentionID:
		return retentionID
	case javaDocumentedID:
		return mustBeDocumentedID
	case javaDeprecatedID:
		return deprecatedID
	}
	return id
}

// javaTargetToKotlin is JAVA_TARGETS_TO_KOTLIN.
func javaTargetToKotlin(entry string) []string {
	switch entry {
	case "TYPE":
		return []string{"CLASS", "FILE"}
	case "ANNOTATION_TYPE":
		return []string{"ANNOTATION_CLASS"}
	case "TYPE_PARAMETER":
		return []string{"TYPE_PARAMETER"}
	case "FIELD":
		return []string{"FIELD"}
	case "LOCAL_VARIABLE":
		return []string{"LOCAL_VARIABLE"}
	case "PARAMETER":
		return []string{"VALUE_PARAMETER"}
	case "CONSTRUCTOR":
		return []string{"CONSTRUCTOR"}
	case "METHOD":
		return []string{"FUNCTION", "PROPERTY_GETTER", "PROPERTY_SETTER"}
	case "TYPE_USE":
		return []string{"TYPE"}
	}
	return nil
}

// annotationTargetOrder is the AnnotationTarget declaration order (the EnumSet iteration order).
var annotationTargetOrder = []string{"CLASS", "ANNOTATION_CLASS", "TYPE_PARAMETER", "PROPERTY", "FIELD", "LOCAL_VARIABLE", "VALUE_PARAMETER",
	"CONSTRUCTOR", "FUNCTION", "PROPERTY_GETTER", "PROPERTY_SETTER", "TYPE", "EXPRESSION", "FILE", "TYPEALIAS"}

// javaDefaultTargetSet is JAVA_DEFAULT_TARGET_SET (KotlinTarget.DEFAULT_TARGET_SET - PROPERTY).
var javaDefaultTargetSet = []string{"CLASS", "FIELD", "LOCAL_VARIABLE", "VALUE_PARAMETER", "CONSTRUCTOR", "FUNCTION", "PROPERTY_GETTER", "PROPERTY_SETTER"}

func enumConst(class sema.ClassId, entry string) sema.ConstValue {
	return sema.ConstValue{Kind: sema.ConstEnum, Class: class, Name: sema.NewName(entry)}
}

// convertAnnotations converts the annotations of a Java declaration (convertAnnotationsToFir
// with isDeprecatedInJavaDoc).
func (f *Facade) convertAnnotations(as []java.Annotation, isDeprecatedInJavadoc bool) []sema.AnnotationValue {
	if len(as) == 0 && !isDeprecatedInJavadoc {
		return nil
	}
	result := make([]sema.AnnotationValue, 0, len(as)+1)
	isDeprecated := false
	javaTarget, kotlinTarget := -1, -1
	for i := range as {
		a := &as[i]
		if a.ClassId == 0 {
			// An unresolved annotation class: FIR keeps an error-typed annotation that no
			// consumer of resolved annotations can match.
			continue
		}
		if a.ClassId == javaDeprecatedID {
			isDeprecated = true
		}
		c := f.convertAnnotation(a, a.ClassId)
		if c.ClassId == targetID {
			if a.ClassId == targetID {
				if kotlinTarget < 0 {
					kotlinTarget = len(result)
				}
			} else if javaTarget < 0 {
				javaTarget = len(result)
			}
		}
		result = append(result, c)
	}
	if !isDeprecated && isDeprecatedInJavadoc {
		result = append(result, deprecatedInJava())
	}
	if kotlinTarget < 0 {
		return result
	}
	// mergeTargetAnnotations.
	var all []sema.ConstValue
	if javaTarget >= 0 {
		all = targetArguments(&result[javaTarget])
	} else {
		for _, t := range javaDefaultTargetSet {
			all = append(all, enumConst(annotationTargetID, t))
		}
	}
	all = append(all, targetArguments(&result[kotlinTarget])...)
	merged := make([]sema.AnnotationValue, 0, len(result))
	for k := range result {
		if k != javaTarget && k != kotlinTarget {
			merged = append(merged, result[k])
		}
	}
	return append(merged, sema.AnnotationValue{ClassId: targetID, Arguments: []sema.AnnotationArgument{
		{Name: nameAllowedTargets, Value: sema.ConstValue{Kind: sema.ConstArray, Array: all}}}})
}

func targetArguments(a *sema.AnnotationValue) []sema.ConstValue {
	for _, arg := range a.Arguments {
		if arg.Name == nameAllowedTargets {
			if arg.Value.Kind == sema.ConstArray {
				return append([]sema.ConstValue(nil), arg.Value.Array...)
			}
			return []sema.ConstValue{arg.Value}
		}
	}
	return nil
}

// deprecatedInJava is DeprecatedInJavaDocAnnotation.toFirAnnotation.
func deprecatedInJava() sema.AnnotationValue {
	return sema.AnnotationValue{ClassId: deprecatedID, Arguments: []sema.AnnotationArgument{
		{Name: nameMessage, Value: sema.ConstValue{Kind: sema.ConstString, S: "Deprecated in Java"}}}}
}

// convertAnnotation is JavaAnnotation.toFirAnnotation for a resolved annotation.
func (f *Facade) convertAnnotation(a *java.Annotation, id sema.ClassId) sema.AnnotationValue {
	var args []sema.AnnotationArgument
	switch id {
	case javaDocumentedID:
	case javaDeprecatedID:
		args = append(args, sema.AnnotationArgument{Name: nameMessage, Value: sema.ConstValue{Kind: sema.ConstString, S: "Deprecated in Java"}})
	case javaTargetID:
		if len(a.Arguments) > 0 {
			v := &a.Arguments[0].Value
			var t sema.ConstValue
			ok := false
			switch v.Kind {
			case java.ArgArray:
				t, ok = mapJavaTargetArguments(v.Elements)
			case java.ArgEnumValue:
				t, ok = mapJavaTargetArguments([]java.AnnotationArgument{{Value: *v}})
			}
			if ok {
				args = append(args, sema.AnnotationArgument{Name: nameAllowedTargets, Value: t})
			}
		}
	case javaRetentionID:
		if len(a.Arguments) > 0 {
			v := &a.Arguments[0].Value
			if v.Kind == java.ArgEnumValue && v.EntryName != 0 {
				r := ""
				switch v.EntryName.String() {
				case "RUNTIME":
					r = "RUNTIME"
				case "CLASS":
					r = "BINARY"
				case "SOURCE":
					r = "SOURCE"
				}
				if r != "" {
					args = append(args, sema.AnnotationArgument{Name: nameValue, Value: enumConst(annotationRetention, r)})
				}
			}
		}
	default:
		// fillAnnotationArgumentMapping: expected types from the annotation class's methods.
		var annotationClass *java.Class
		if c := f.ModelClass(id); c != nil && c.IsAnnotationType {
			annotationClass = c
		}
		for i := range a.Arguments {
			arg := &a.Arguments[i]
			name := arg.Name
			if name == 0 {
				name = nameValue
			}
			var expected *java.Type
			if annotationClass != nil {
				for k := range annotationClass.Methods {
					if annotationClass.Methods[k].Name == name {
						expected = &annotationClass.Methods[k].ReturnType
						break
					}
				}
			}
			if v, ok := f.convertArgument(&arg.Value, expected); ok {
				args = append(args, sema.AnnotationArgument{Name: name, Value: v})
			}
		}
	}
	return sema.AnnotationValue{ClassId: mappedAnnotationClassId(id), Arguments: args}
}

// mapJavaTargetArguments is mapJavaTargetArguments: false when an element is not an enum entry.
func mapJavaTargetArguments(targets []java.AnnotationArgument) (sema.ConstValue, bool) {
	var set []string
	for i := range targets {
		v := &targets[i].Value
		if v.Kind != java.ArgEnumValue {
			return sema.ConstValue{}, false
		}
		if v.EntryName == 0 {
			continue
		}
		for _, k := range javaTargetToKotlin(v.EntryName.String()) {
			if !contains(set, k) {
				set = append(set, k)
			}
		}
	}
	var items []sema.ConstValue
	for _, t := range annotationTargetOrder {
		if contains(set, t) {
			items = append(items, enumConst(annotationTargetID, t))
		}
	}
	return sema.ConstValue{Kind: sema.ConstArray, Array: items}, true
}

// convertArgument is JavaAnnotationArgument.toFirExpression; false for arguments FIR turns into
// error expressions (unknown values, enum entries without a class).
func (f *Facade) convertArgument(v *java.AnnotationArgumentValue, expected *java.Type) (sema.ConstValue, bool) {
	expectedIsArray := expected != nil && expected.Kind == java.TypeArray
	elementExpected := expected
	if expectedIsArray {
		elementExpected = expected.Component
	}
	var c sema.ConstValue
	switch v.Kind {
	case java.ArgLiteral:
		if v.Literal == nil {
			c = sema.ConstValue{Kind: sema.ConstNull}
		} else {
			c = constantWithExpectedType(v.Literal, elementExpected)
		}
	case java.ArgArray:
		c = sema.ConstValue{Kind: sema.ConstArray}
		for i := range v.Elements {
			if e, ok := f.convertArgument(&v.Elements[i].Value, elementExpected); ok {
				c.Array = append(c.Array, e)
			}
		}
	case java.ArgEnumValue:
		class := v.EnumClass
		if class == 0 && elementExpected != nil && elementExpected.Kind == java.TypeClassifier &&
			elementExpected.Classifier.Classifier.Kind == java.ClassifierClass {
			class = elementExpected.Classifier.Classifier.Class
		}
		if class == 0 {
			return sema.ConstValue{}, false
		}
		entry := v.EntryName
		if entry == 0 {
			entry = sema.KnownNoNameProvided
		}
		c = sema.ConstValue{Kind: sema.ConstEnum, Class: class, Name: entry}
	case java.ArgClassObject:
		c = sema.ConstValue{Kind: sema.ConstClass, Type: f.converter(nil).toResolvedType(v.ClassObject, modeDefault)}
	case java.ArgAnnotation:
		if v.Annotation.ClassId == 0 {
			return sema.ConstValue{}, false
		}
		an := f.convertAnnotation(v.Annotation, v.Annotation.ClassId)
		c = sema.ConstValue{Kind: sema.ConstAnnotation, Annotation: &an}
	default:
		return sema.ConstValue{}, false
	}
	if expectedIsArray && c.Kind != sema.ConstArray {
		return sema.ConstValue{Kind: sema.ConstArray, Array: []sema.ConstValue{c}}, true
	}
	return c, true
}

// constantWithExpectedType is createConstantOrError(expectedConeType): Java annotation literals
// of integral parameters are ints in sources; the expected type narrows or widens them.
func constantWithExpectedType(c *java.Constant, expected *java.Type) sema.ConstValue {
	if c.Kind == java.ConstInt && expected != nil && expected.Kind == java.TypePrimitive {
		switch expected.Primitive {
		case java.PrimByte:
			return sema.ConstValue{Kind: sema.ConstByte, I: int64(int8(c.I))}
		case java.PrimShort:
			return sema.ConstValue{Kind: sema.ConstShort, I: int64(int16(c.I))}
		case java.PrimLong:
			return sema.ConstValue{Kind: sema.ConstLong, I: c.I}
		}
	}
	return constant(c)
}

// constant is createConstantIfAny for a Java constant value.
func constant(c *java.Constant) sema.ConstValue {
	switch c.Kind {
	case java.ConstBoolean:
		return sema.ConstValue{Kind: sema.ConstBool, I: c.I}
	case java.ConstChar:
		return sema.ConstValue{Kind: sema.ConstChar, I: c.I}
	case java.ConstByte:
		return sema.ConstValue{Kind: sema.ConstByte, I: c.I}
	case java.ConstShort:
		return sema.ConstValue{Kind: sema.ConstShort, I: c.I}
	case java.ConstInt:
		return sema.ConstValue{Kind: sema.ConstInt, I: c.I}
	case java.ConstLong:
		return sema.ConstValue{Kind: sema.ConstLong, I: c.I}
	case java.ConstFloat:
		return sema.ConstValue{Kind: sema.ConstFloat, F: c.F}
	case java.ConstDouble:
		return sema.ConstValue{Kind: sema.ConstDouble, F: c.F}
	}
	return sema.ConstValue{Kind: sema.ConstString, S: c.S}
}

// hasMetadataAnnotation is JavaClass.hasMetadataAnnotation(): @kotlin.Metadata with a k
// argument.
func hasMetadataAnnotation(as []java.Annotation) bool {
	for i := range as {
		if as[i].ClassId != metadataID {
			continue
		}
		for _, arg := range as[i].Arguments {
			if arg.Name != 0 && arg.Name.String() == "k" {
				return true
			}
		}
	}
	return false
}
