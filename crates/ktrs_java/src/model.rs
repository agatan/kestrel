//! Port of `core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/structure/{javaElements.kt,
//! javaTypes.kt,annotationArguments.kt,javaLoading.kt}` from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! The Java structure model: what the Kotlin frontend knows about a Java class, independent of
//! whether it was read from a class file ([`crate::binary`]) or parsed from source
//! ([`crate::source`]).
//!
//! Differences from the upstream interfaces, all forced by Rust ownership and all lossless for the
//! consumer (the FIR Java facade):
//! - Elements are plain immutable data. A class is built as a whole, on demand, by a
//!   [`crate::JavaModelSession`]; there is no per-property laziness.
//! - Classifiers inside types are not loaded classes but [`JavaClassifier`] references: a
//!   [`ClassId`] (FIR lookup tag), a [`JavaTypeParameterRef`] (owner + name, replacing upstream's
//!   object identity of `JavaTypeParameter`), or an unresolved qualified name (`classifier == null`).
//! - `isRaw` is computed when the type is built. Raw types carry no type arguments (java-direct pads
//!   them with `null`s; FIR ignores the arguments of raw types).
//! - `outerClass` is implied by the class id; `findInnerClass` is a session query.

use ktrs_sema::name::{ClassId, FqName, Name};

/// `org.jetbrains.kotlin.builtins.PrimitiveType`; `void` is represented by its absence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimitiveType {
    Boolean,
    Char,
    Byte,
    Short,
    Int,
    Float,
    Long,
    Double,
}

impl PrimitiveType {
    pub fn java_name(self) -> &'static str {
        match self {
            PrimitiveType::Boolean => "boolean",
            PrimitiveType::Char => "char",
            PrimitiveType::Byte => "byte",
            PrimitiveType::Short => "short",
            PrimitiveType::Int => "int",
            PrimitiveType::Float => "float",
            PrimitiveType::Long => "long",
            PrimitiveType::Double => "double",
        }
    }
}

/// The visibilities a Java declaration can have (`Visibilities` / `JavaVisibilities`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JavaVisibility {
    Public,
    Private,
    /// `JavaVisibilities.ProtectedAndPackage`: non-static `protected`.
    ProtectedAndPackage,
    /// `JavaVisibilities.ProtectedStaticVisibility`: static `protected`.
    ProtectedStatic,
    /// `JavaVisibilities.PackageVisibility`: no modifier.
    Package,
    /// `Visibilities.Local`: value parameters.
    Local,
}

/// `JavaModifierListOwner`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JavaModifiers {
    pub visibility: JavaVisibility,
    pub is_abstract: bool,
    pub is_static: bool,
    pub is_final: bool,
}

/// A byte range in a source file, for source elements (`JavaDirectSourceElementOwner`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceSpan {
    pub start: u32,
    pub end: u32,
}

/// Index of a Java source file in its [`crate::JavaModelSession`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceFileId(pub u32);

/// Where a class comes from (`isFromSource`, `VirtualFileBoundJavaClass.virtualFile`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JavaClassOrigin {
    Binary {
        /// Process-wide identity of the classpath root providing the class file.
        root: ktrs_jvm::RootKey,
        /// Path of the class file within the root.
        path: Box<str>,
    },
    Source {
        file: SourceFileId,
        span: SourceSpan,
    },
}

/// `JavaClass`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaClass {
    /// `JavaClass.classId`: nested classes are nested ids, so `outerClass` is `class_id.outer()`.
    pub class_id: ClassId,
    pub origin: JavaClassOrigin,
    pub modifiers: JavaModifiers,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub is_deprecated_in_javadoc: bool,
    pub type_parameters: thin_vec::ThinVec<JavaTypeParameter>,
    /// Binary: the superclass (if any) first, then the interfaces. Source: implicit supertypes
    /// (`Enum<E>`, `Annotation`, `Record`, `Object`) as java-direct adds them.
    pub supertypes: thin_vec::ThinVec<JavaClassifierType>,
    /// Simple names of the directly declared member classes.
    pub inner_class_names: thin_vec::ThinVec<Name>,
    pub is_interface: bool,
    pub is_annotation_type: bool,
    pub is_enum: bool,
    pub is_record: bool,
    pub is_value: bool,
    pub is_sealed: bool,
    pub permitted_types: thin_vec::ThinVec<JavaClassifierType>,
    pub methods: thin_vec::ThinVec<JavaMethod>,
    pub fields: thin_vec::ThinVec<JavaField>,
    pub constructors: thin_vec::ThinVec<JavaConstructor>,
    pub record_components: thin_vec::ThinVec<JavaRecordComponent>,
    /// `hasDefaultConstructor()`: never for binary classes (all constructors are explicit there).
    pub has_default_constructor: bool,
}

impl JavaClass {
    pub fn name(&self) -> Name {
        self.class_id.short_name()
    }

    pub fn fq_name(&self) -> FqName {
        self.class_id.as_fq_name()
    }

    pub fn outer_class(&self) -> Option<ClassId> {
        self.class_id.outer()
    }

    pub fn is_from_source(&self) -> bool {
        matches!(self.origin, JavaClassOrigin::Source { .. })
    }

    pub fn find_annotation(&self, fq_name: FqName) -> Option<&JavaAnnotation> {
        find_annotation(&self.annotations, fq_name)
    }
}

/// `JavaMember.isObjectMethodInInterface()` (javaLoading.kt).
pub fn is_object_method_in_interface(containing_class: &JavaClass, method: &JavaMethod) -> bool {
    containing_class.is_interface && is_object_method(method)
}

fn is_object_method(method: &JavaMethod) -> bool {
    match method.name.as_str() {
        "toString" | "hashCode" => method.value_parameters.is_empty(),
        "equals" => is_method_with_one_object_parameter(method),
        _ => false,
    }
}

fn is_method_with_one_object_parameter(method: &JavaMethod) -> bool {
    let [parameter] = method.value_parameters.as_slice() else {
        return false;
    };
    let JavaType::Classifier(ty) = &parameter.ty else {
        return false;
    };
    matches!(ty.classifier, JavaClassifier::Class(id) if id.as_string() == "java/lang/Object")
}

/// `JavaMethod`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaMethod {
    pub name: Name,
    pub modifiers: JavaModifiers,
    pub is_native: bool,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub is_deprecated_in_javadoc: bool,
    pub type_parameters: thin_vec::ThinVec<JavaTypeParameter>,
    pub value_parameters: thin_vec::ThinVec<JavaValueParameter>,
    pub return_type: JavaType,
    /// `annotationParameterDefaultValue`; `hasAnnotationParameterDefaultValue` is `is_some()`.
    pub annotation_parameter_default_value: Option<JavaAnnotationArgument>,
    pub source: Option<SourceSpan>,
}

/// `JavaConstructor`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaConstructor {
    pub modifiers: JavaModifiers,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub is_deprecated_in_javadoc: bool,
    pub type_parameters: thin_vec::ThinVec<JavaTypeParameter>,
    pub value_parameters: thin_vec::ThinVec<JavaValueParameter>,
    pub source: Option<SourceSpan>,
}

/// `JavaField`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaField {
    pub name: Name,
    pub modifiers: JavaModifiers,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub is_deprecated_in_javadoc: bool,
    pub is_enum_entry: bool,
    pub ty: JavaType,
    /// `initializerValue`: the constant value of a constant variable (JLS 4.12.4).
    pub initializer_value: Option<JavaConstant>,
    pub has_constant_not_null_initializer: bool,
    /// Whether the declaration has an initializer expression at all (binary: only constants).
    pub has_initializer: bool,
    pub source: Option<SourceSpan>,
}

/// `JavaValueParameter`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaValueParameter {
    /// `None` when the name is unknown (binary without `MethodParameters`).
    pub name: Option<Name>,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub ty: JavaType,
    pub is_vararg: bool,
    pub is_from_source: bool,
    pub source: Option<SourceSpan>,
}

/// `JavaRecordComponent`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaRecordComponent {
    pub name: Name,
    pub modifiers: JavaModifiers,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
    pub ty: JavaType,
    pub is_vararg: bool,
    pub source: Option<SourceSpan>,
}

/// `JavaTypeParameter`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaTypeParameter {
    pub name: Name,
    pub upper_bounds: thin_vec::ThinVec<JavaClassifierType>,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
}

/// What declares a type parameter. Together with the name this replaces upstream's object
/// identity of `JavaTypeParameter` (FIR's `JavaTypeParameterStack` maps it to a symbol).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeParameterOwner {
    Class(ClassId),
    /// `index` into [`JavaClass::methods`].
    Method {
        class: ClassId,
        index: u32,
    },
    /// `index` into [`JavaClass::constructors`].
    Constructor {
        class: ClassId,
        index: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JavaTypeParameterRef {
    pub owner: TypeParameterOwner,
    pub name: Name,
}

/// `JavaClassifierType.classifier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JavaClassifier {
    /// A class that exists (Java source or binary, or a Kotlin class seen through light classes).
    Class(ClassId),
    TypeParameter(JavaTypeParameterRef),
    /// `classifier == null`: nothing found; carries `classifierQualifiedName`.
    Unresolved(FqName),
}

/// `JavaType`.
#[derive(Clone, Debug, PartialEq)]
pub enum JavaType {
    Classifier(JavaClassifierType),
    Primitive(JavaPrimitiveType),
    Array(JavaArrayType),
    Wildcard(JavaWildcardType),
}

impl JavaType {
    pub fn annotations(&self) -> &[JavaAnnotation] {
        match self {
            JavaType::Classifier(t) => &t.annotations,
            JavaType::Primitive(t) => &t.annotations,
            JavaType::Array(t) => &t.annotations,
            JavaType::Wildcard(t) => &t.annotations,
        }
    }

    pub fn annotations_mut(&mut self) -> &mut thin_vec::ThinVec<JavaAnnotation> {
        match self {
            JavaType::Classifier(t) => &mut t.annotations,
            JavaType::Primitive(t) => &mut t.annotations,
            JavaType::Array(t) => &mut t.annotations,
            JavaType::Wildcard(t) => &mut t.annotations,
        }
    }

    /// `isSuperWildcard()`.
    pub fn is_super_wildcard(&self) -> bool {
        matches!(self, JavaType::Wildcard(w) if w.bound.is_some() && !w.is_extends)
    }

    pub fn primitive(ty: Option<PrimitiveType>) -> JavaType {
        JavaType::Primitive(JavaPrimitiveType {
            ty,
            annotations: thin_vec::ThinVec::new(),
        })
    }
}

/// `JavaClassifierType`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaClassifierType {
    pub classifier: JavaClassifier,
    /// Arguments for the type parameters of the class, then of its outer classes (innermost
    /// first), up to the first static class. Empty when [`Self::is_raw`].
    pub type_arguments: thin_vec::ThinVec<JavaType>,
    pub is_raw: bool,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
}

impl JavaClassifierType {
    pub fn new(classifier: JavaClassifier) -> JavaClassifierType {
        JavaClassifierType {
            classifier,
            type_arguments: thin_vec::ThinVec::new(),
            is_raw: false,
            annotations: thin_vec::ThinVec::new(),
        }
    }

    /// `classifierQualifiedName`.
    pub fn classifier_qualified_name(&self) -> String {
        match self.classifier {
            JavaClassifier::Class(id) => id.as_fq_name().as_string(),
            JavaClassifier::TypeParameter(p) => p.name.as_str().to_string(),
            JavaClassifier::Unresolved(fq) => fq.as_string(),
        }
    }
}

/// `JavaPrimitiveType`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaPrimitiveType {
    /// `None` is `void`.
    pub ty: Option<PrimitiveType>,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
}

/// `JavaArrayType`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaArrayType {
    pub component_type: Box<JavaType>,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
}

/// `JavaWildcardType`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaWildcardType {
    pub bound: Option<Box<JavaType>>,
    pub is_extends: bool,
    pub annotations: thin_vec::ThinVec<JavaAnnotation>,
}

/// `JavaAnnotation`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaAnnotation {
    pub class_id: Option<ClassId>,
    pub arguments: thin_vec::ThinVec<JavaAnnotationArgument>,
    /// `isFreshlySupportedTypeUseAnnotation`: set for class-file type annotations in the positions
    /// that were not loaded before (see `BinaryJavaAnnotation`).
    pub is_freshly_supported_type_use: bool,
}

impl JavaAnnotation {
    /// `isResolvedTo`.
    pub fn is_resolved_to(&self, fq_name: FqName) -> bool {
        self.class_id.is_some_and(|id| id.as_fq_name() == fq_name)
    }
}

pub fn find_annotation(annotations: &[JavaAnnotation], fq_name: FqName) -> Option<&JavaAnnotation> {
    annotations.iter().find(|a| a.is_resolved_to(fq_name))
}

/// `JavaAnnotationArgument`.
#[derive(Clone, Debug, PartialEq)]
pub struct JavaAnnotationArgument {
    pub name: Option<Name>,
    pub value: JavaAnnotationArgumentValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JavaAnnotationArgumentValue {
    /// `JavaLiteralAnnotationArgument`; `None` for a `null` literal.
    Literal(Option<JavaConstant>),
    /// `JavaArrayAnnotationArgument`; elements have no names.
    Array(thin_vec::ThinVec<JavaAnnotationArgument>),
    /// `JavaEnumValueAnnotationArgument`.
    EnumValue {
        enum_class_id: Option<ClassId>,
        entry_name: Option<Name>,
    },
    /// `JavaClassObjectAnnotationArgument`.
    ClassObject(JavaType),
    /// `JavaAnnotationAsAnnotationArgument`.
    Annotation(Box<JavaAnnotation>),
    /// `JavaUnknownAnnotationArgument`.
    Unknown,
}

/// A Java constant value (`Any?` of `initializerValue` / literal annotation arguments).
#[derive(Clone, Debug, PartialEq)]
pub enum JavaConstant {
    Boolean(bool),
    /// UTF-16 code unit.
    Char(u16),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    /// Lone surrogates are replaced by U+FFFD (as everywhere in ktrs).
    String(Box<str>),
}
