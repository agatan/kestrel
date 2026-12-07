// Package java is the Java structure model of kestrel (org.jetbrains.kotlin.load.java.structure)
// with its two producers: class files (binary.go, upstream impl/classFiles) and Java sources
// (source/, upstream compiler/java-direct). Port of crates/kestrel_java.
package java

// Port of crates/kestrel_java/src/model.rs (javaElements.kt, javaTypes.kt,
// annotationArguments.kt, javaLoading.kt of the Kotlin project, Apache License 2.0).
//
// Elements are plain immutable data, built per class on demand by a Session. Classifiers in
// types are references (a ClassId, a type parameter reference, or an unresolved name), not
// loaded classes. isRaw is computed when a type is built; raw types carry no arguments.

import (
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/sema"
)

// PrimitiveType is org.jetbrains.kotlin.builtins.PrimitiveType; void is PrimVoid.
type PrimitiveType uint8

const (
	PrimVoid PrimitiveType = iota
	PrimBoolean
	PrimChar
	PrimByte
	PrimShort
	PrimInt
	PrimFloat
	PrimLong
	PrimDouble
)

func (p PrimitiveType) JavaName() string {
	return [...]string{"void", "boolean", "char", "byte", "short", "int", "float", "long", "double"}[p]
}

// Visibility is a Java declaration's visibility.
type Visibility uint8

const (
	VisPublic Visibility = iota
	VisPrivate
	// VisProtectedAndPackage is JavaVisibilities.ProtectedAndPackage (non-static protected).
	VisProtectedAndPackage
	// VisProtectedStatic is JavaVisibilities.ProtectedStaticVisibility.
	VisProtectedStatic
	// VisPackage is JavaVisibilities.PackageVisibility (no modifier).
	VisPackage
	// VisLocal is Visibilities.Local (value parameters).
	VisLocal
)

// Modifiers is JavaModifierListOwner.
type Modifiers struct {
	Visibility                    Visibility
	IsAbstract, IsStatic, IsFinal bool
}

// SourceSpan is a byte range in a source file.
type SourceSpan struct{ Start, End uint32 }

// SourceFileId indexes a source file of a Session.
type SourceFileId uint32

// Origin is where a class comes from: a class file (Root, Path) or a source file.
type Origin struct {
	IsSource bool
	Root     classpath.RootKey
	Path     string
	File     SourceFileId
	Span     SourceSpan
}

// Class is JavaClass.
type Class struct {
	ClassId               sema.ClassId
	Origin                Origin
	Modifiers             Modifiers
	Annotations           []Annotation
	IsDeprecatedInJavadoc bool
	TypeParameters        []TypeParameter
	// Supertypes: binary, the superclass (if any) then the interfaces; source, with the
	// implicit supertypes java-direct adds (Enum<E>, Annotation, Record, Object).
	Supertypes                                                         []ClassifierType
	InnerClassNames                                                    []sema.Name
	IsInterface, IsAnnotationType, IsEnum, IsRecord, IsValue, IsSealed bool
	PermittedTypes                                                     []ClassifierType
	Methods                                                            []Method
	Fields                                                             []Field
	Constructors                                                       []Constructor
	RecordComponents                                                   []RecordComponent
	// HasDefaultConstructor is never set for binary classes.
	HasDefaultConstructor bool
}

func (c *Class) Name() sema.Name             { return c.ClassId.ShortName() }
func (c *Class) FqName() sema.FqName         { return c.ClassId.FqName() }
func (c *Class) IsFromSource() bool          { return c.Origin.IsSource }
func (c *Class) Outer() (sema.ClassId, bool) { return c.ClassId.Outer() }

func (c *Class) FindAnnotation(fq sema.FqName) *Annotation { return FindAnnotation(c.Annotations, fq) }

// IsObjectMethodInInterface is JavaMember.isObjectMethodInInterface().
func IsObjectMethodInInterface(c *Class, m *Method) bool { return c.IsInterface && isObjectMethod(m) }

func isObjectMethod(m *Method) bool {
	switch m.Name.String() {
	case "toString", "hashCode":
		return len(m.ValueParameters) == 0
	case "equals":
		if len(m.ValueParameters) != 1 {
			return false
		}
		t := m.ValueParameters[0].Type
		return t.Kind == TypeClassifier && t.Classifier.Classifier.Kind == ClassifierClass &&
			t.Classifier.Classifier.Class.String() == "java/lang/Object"
	}
	return false
}

// Method is JavaMethod.
type Method struct {
	Name                  sema.Name
	Modifiers             Modifiers
	IsNative              bool
	Annotations           []Annotation
	IsDeprecatedInJavadoc bool
	TypeParameters        []TypeParameter
	ValueParameters       []ValueParameter
	ReturnType            Type
	// AnnotationParameterDefaultValue: hasAnnotationParameterDefaultValue is != nil.
	AnnotationParameterDefaultValue *AnnotationArgument
	Source                          *SourceSpan
}

// Constructor is JavaConstructor.
type Constructor struct {
	Modifiers             Modifiers
	Annotations           []Annotation
	IsDeprecatedInJavadoc bool
	TypeParameters        []TypeParameter
	ValueParameters       []ValueParameter
	Source                *SourceSpan
	// IsCompact: a compact canonical record constructor (sources; no parameter list, as in
	// java-direct; kotlinc's PSI gives it the record components as parameters).
	IsCompact bool
}

// Field is JavaField.
type Field struct {
	Name                  sema.Name
	Modifiers             Modifiers
	Annotations           []Annotation
	IsDeprecatedInJavadoc bool
	IsEnumEntry           bool
	Type                  Type
	// InitializerValue is the value of a constant variable (JLS 4.12.4).
	InitializerValue              *Constant
	HasConstantNotNullInitializer bool
	// HasInitializer: an initializer expression at all (binary: only constants).
	HasInitializer bool
	Source         *SourceSpan
}

// ValueParameter is JavaValueParameter.
type ValueParameter struct {
	// Name is 0 when unknown (binary without MethodParameters).
	Name         sema.Name
	Annotations  []Annotation
	Type         Type
	IsVararg     bool
	IsFromSource bool
	Source       *SourceSpan
}

// RecordComponent is JavaRecordComponent.
type RecordComponent struct {
	Name        sema.Name
	Modifiers   Modifiers
	Annotations []Annotation
	Type        Type
	IsVararg    bool
	Source      *SourceSpan
}

// TypeParameter is JavaTypeParameter.
type TypeParameter struct {
	Name        sema.Name
	UpperBounds []ClassifierType
	Annotations []Annotation
}

// OwnerKind is what declares a type parameter.
type OwnerKind uint8

const (
	OwnerClass OwnerKind = iota
	// OwnerMethod: Index into Class.Methods.
	OwnerMethod
	// OwnerConstructor: Index into Class.Constructors.
	OwnerConstructor
)

// TypeParameterOwner is the declaration of a type parameter; with the name it replaces
// upstream's object identity of JavaTypeParameter.
type TypeParameterOwner struct {
	Kind  OwnerKind
	Class sema.ClassId
	Index uint32
}

type TypeParameterRef struct {
	Owner TypeParameterOwner
	Name  sema.Name
}

// ClassifierKind is the JavaClassifierType.classifier variant.
type ClassifierKind uint8

const (
	ClassifierClass ClassifierKind = iota
	ClassifierTypeParameter
	// ClassifierUnresolved: nothing found (classifier == null); Unresolved is the name.
	ClassifierUnresolved
)

type Classifier struct {
	Kind       ClassifierKind
	Class      sema.ClassId
	Param      TypeParameterRef
	Unresolved sema.FqName
}

// TypeKind is the JavaType variant.
type TypeKind uint8

const (
	TypeClassifier TypeKind = iota
	TypePrimitive
	TypeArray
	TypeWildcard
)

// Type is JavaType. Classifier for TypeClassifier; Primitive for TypePrimitive; Component for
// TypeArray; Bound (nil: none) and IsExtends for TypeWildcard.
type Type struct {
	Kind        TypeKind
	Classifier  *ClassifierType
	Primitive   PrimitiveType
	Component   *Type
	Bound       *Type
	IsExtends   bool
	annotations []Annotation // of primitive, array and wildcard types
}

// Annotations are the type's annotations.
func (t *Type) Annotations() []Annotation {
	if t.Kind == TypeClassifier {
		return t.Classifier.Annotations
	}
	return t.annotations
}

// SetAnnotations replaces the type's annotations.
func (t *Type) SetAnnotations(a []Annotation) {
	if t.Kind == TypeClassifier {
		t.Classifier.Annotations = a
		return
	}
	t.annotations = a
}

// IsSuperWildcard is isSuperWildcard().
func (t *Type) IsSuperWildcard() bool {
	return t.Kind == TypeWildcard && t.Bound != nil && !t.IsExtends
}

func PrimitiveTypeOf(p PrimitiveType) Type    { return Type{Kind: TypePrimitive, Primitive: p} }
func ClassifierTypeOf(c *ClassifierType) Type { return Type{Kind: TypeClassifier, Classifier: c} }

// ClassifierType is JavaClassifierType.
type ClassifierType struct {
	Classifier Classifier
	// TypeArguments for the class's type parameters, then the outer classes' (innermost first)
	// up to the first static class; empty when IsRaw.
	TypeArguments []Type
	IsRaw         bool
	Annotations   []Annotation
}

// ClassifierQualifiedName is classifierQualifiedName.
func (t *ClassifierType) ClassifierQualifiedName() string {
	switch t.Classifier.Kind {
	case ClassifierClass:
		return t.Classifier.Class.FqName().String()
	case ClassifierTypeParameter:
		return t.Classifier.Param.Name.String()
	}
	return t.Classifier.Unresolved.String()
}

// Annotation is JavaAnnotation.
type Annotation struct {
	// ClassId is 0 when unresolved.
	ClassId   sema.ClassId
	Arguments []AnnotationArgument
	// IsFreshlySupportedTypeUse marks class-file type annotations in positions not loaded
	// before (BinaryJavaAnnotation).
	IsFreshlySupportedTypeUse bool
}

// IsResolvedTo is isResolvedTo.
func (a *Annotation) IsResolvedTo(fq sema.FqName) bool {
	return a.ClassId != 0 && a.ClassId.FqName() == fq
}

func FindAnnotation(list []Annotation, fq sema.FqName) *Annotation {
	for i := range list {
		if list[i].IsResolvedTo(fq) {
			return &list[i]
		}
	}
	return nil
}

// AnnotationArgument is JavaAnnotationArgument (Name 0: none).
type AnnotationArgument struct {
	Name  sema.Name
	Value AnnotationArgumentValue
}

type ArgumentKind uint8

const (
	// ArgLiteral: Literal (nil for a null literal).
	ArgLiteral ArgumentKind = iota
	// ArgArray: Elements (without names).
	ArgArray
	// ArgEnumValue: EnumClass, EntryName (0: unknown).
	ArgEnumValue
	// ArgClassObject: ClassObject.
	ArgClassObject
	// ArgAnnotation: Annotation.
	ArgAnnotation
	ArgUnknown
)

type AnnotationArgumentValue struct {
	Kind        ArgumentKind
	Literal     *Constant
	Elements    []AnnotationArgument
	EnumClass   sema.ClassId
	EntryName   sema.Name
	ClassObject *Type
	Annotation  *Annotation
}

type ConstantKind uint8

const (
	ConstBoolean ConstantKind = iota
	ConstChar
	ConstByte
	ConstShort
	ConstInt
	ConstLong
	ConstFloat
	ConstDouble
	ConstString
)

// Constant is a Java constant value: integral kinds in I (Char: the UTF-16 unit), Float in F
// (as float32), Double in F, String in S (lone surrogates are U+FFFD).
type Constant struct {
	Kind ConstantKind
	I    int64
	F    float64
	S    string
}
