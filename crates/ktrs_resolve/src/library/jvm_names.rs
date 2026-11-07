//! Port of the JVM naming helpers used by binary-library loading, from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! - `FileBasedKotlinClass.resolveNameByInternalName` / `resolveKotlinNameByType`
//!   (compiler/frontend.common.jvm/src/org/jetbrains/kotlin/load/kotlin/FileBasedKotlinClass.java)
//! - `JavaToKotlinClassMap` (core/compiler.common.jvm/src/org/jetbrains/kotlin/builtins/jvm/
//!   JavaToKotlinClassMap.kt): the class-literal mapping (`mapJavaToKotlin`) and the Kotlin -> Java
//!   direction used by `JvmBuiltInsSignatures.isSerializableInJava`.
//! - `ClassMapperLite` (core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/
//!   ClassMapperLite.kt)
//! - `SpecialJvmAnnotations` (core/deserialization.common.jvm/src/org/jetbrains/kotlin/
//!   SpecialJvmAnnotations.kt)

use std::sync::LazyLock;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_jvm::classfile::InnerClass;
use ktrs_sema::name::{ClassId, FqName, Name};

/// `FileBasedKotlinClass.InnerClassesInfo`: inner class internal name -> (outer, simple name).
pub(crate) struct InnerClassesInfo {
    map: FxHashMap<Box<str>, (Option<Box<str>>, Option<Box<str>>)>,
}

impl InnerClassesInfo {
    pub(crate) fn new(inner_classes: &[InnerClass<'_>]) -> InnerClassesInfo {
        let mut map = FxHashMap::default();
        for ic in inner_classes {
            // `map.put` semantics: a later entry for the same name replaces the earlier one.
            map.insert(
                ic.inner_class.as_ref().into(),
                (
                    ic.outer_class.as_deref().map(Into::into),
                    ic.inner_name.as_deref().map(Into::into),
                ),
            );
        }
        InnerClassesInfo { map }
    }

    /// `resolveNameByInternalName`.
    pub(crate) fn resolve_name_by_internal_name(&self, name: &str) -> ClassId {
        if !name.contains('$') {
            return top_level_from_internal(name);
        }
        let mut classes: Vec<&str> = Vec::with_capacity(1);
        let mut local = false;
        let mut name = name;
        while let Some((outer, inner)) = self.map.get(name) {
            match outer {
                None => {
                    local = true;
                    break;
                }
                Some(outer) => {
                    // `innerSimpleName` is null for anonymous classes, which always have a null
                    // outer name and stop the loop above; javac never emits an outer without a name.
                    classes.push(inner.as_deref().unwrap_or(""));
                    name = outer;
                }
            }
        }
        let outermost = FqName::parse(&name.replace('/', "."));
        classes.push(outermost.short_name().as_str());
        classes.reverse();
        let relative = FqName::from_segments(classes.iter().map(|s| Name::new(s)));
        ClassId::new(
            outermost.parent().expect("non-root class name"),
            relative,
            local,
        )
    }

    /// `resolveNameByDesc`: `Lpkg/A$B;` -> class id. `None` if `desc` is not an object descriptor.
    pub(crate) fn resolve_name_by_desc(&self, desc: &str) -> Option<ClassId> {
        let name = desc.strip_prefix('L')?.strip_suffix(';')?;
        Some(self.resolve_name_by_internal_name(name))
    }

    /// `resolveKotlinNameByType`: a class literal's class id (`ClassLiteralValue.classId`; the
    /// array nesting is not kept by FIR's `AnnotationsLoader`). `None` for descriptors that are
    /// neither primitive nor object types (`V`).
    pub(crate) fn resolve_kotlin_name_by_type(&self, type_desc: &str) -> Option<ClassId> {
        let dimensions = type_desc.bytes().take_while(|&b| b == b'[').count();
        let element = &type_desc[dimensions..];
        if let Some(primitive) = primitive_by_desc(element) {
            let name = if dimensions > 0 {
                format!("{primitive}Array")
            } else {
                primitive.to_string()
            };
            return Some(ClassId::top_level(
                FqName::ROOT.child(Name::new("kotlin")),
                Name::new(&name),
            ));
        }
        let java = self.resolve_name_by_desc(element)?;
        Some(map_java_to_kotlin(java.as_fq_name()).unwrap_or(java))
    }
}

fn top_level_from_internal(name: &str) -> ClassId {
    let fq = FqName::parse(&name.replace('/', "."));
    ClassId::top_level(fq.parent().expect("non-root class name"), fq.short_name())
}

/// `JvmPrimitiveType.getByDesc(desc)?.primitiveType.typeName`.
fn primitive_by_desc(desc: &str) -> Option<&'static str> {
    Some(match desc {
        "Z" => "Boolean",
        "C" => "Char",
        "B" => "Byte",
        "S" => "Short",
        "I" => "Int",
        "F" => "Float",
        "J" => "Long",
        "D" => "Double",
        _ => return None,
    })
}

fn cid(s: &str) -> ClassId {
    ClassId::from_string(s)
}

struct ClassMaps {
    java_to_kotlin: FxHashMap<FqName, ClassId>,
    kotlin_to_java: FxHashMap<FqName, ClassId>,
}

const BIG_ARITY: usize = 23;
const PRIMITIVES: [(&str, &str); 8] = [
    ("Boolean", "Boolean"),
    ("Character", "Char"),
    ("Byte", "Byte"),
    ("Short", "Short"),
    ("Integer", "Int"),
    ("Float", "Float"),
    ("Long", "Long"),
    ("Double", "Double"),
];

static CLASS_MAPS: LazyLock<ClassMaps> = LazyLock::new(|| {
    let mut m = ClassMaps {
        java_to_kotlin: FxHashMap::default(),
        kotlin_to_java: FxHashMap::default(),
    };
    fn add(m: &mut ClassMaps, java: ClassId, kotlin: ClassId) {
        m.java_to_kotlin.insert(java.as_fq_name(), kotlin);
        m.kotlin_to_java.insert(kotlin.as_fq_name(), java);
    }
    for (java, kotlin) in [
        ("java/lang/Object", "kotlin/Any"),
        ("java/lang/String", "kotlin/String"),
        ("java/lang/CharSequence", "kotlin/CharSequence"),
        ("java/lang/Throwable", "kotlin/Throwable"),
        ("java/lang/Cloneable", "kotlin/Cloneable"),
        ("java/lang/Number", "kotlin/Number"),
        ("java/lang/Comparable", "kotlin/Comparable"),
        ("java/lang/Enum", "kotlin/Enum"),
        ("java/lang/annotation/Annotation", "kotlin/Annotation"),
    ] {
        add(&mut m, cid(java), cid(kotlin));
    }
    // mutabilityMappings: java class <-> read-only Kotlin class; mutable Kotlin class -> java.
    for (java, read_only, mutable) in [
        (
            "java/lang/Iterable",
            "kotlin/collections/Iterable",
            "kotlin/collections/MutableIterable",
        ),
        (
            "java/util/Iterator",
            "kotlin/collections/Iterator",
            "kotlin/collections/MutableIterator",
        ),
        (
            "java/util/Collection",
            "kotlin/collections/Collection",
            "kotlin/collections/MutableCollection",
        ),
        (
            "java/util/List",
            "kotlin/collections/List",
            "kotlin/collections/MutableList",
        ),
        (
            "java/util/Set",
            "kotlin/collections/Set",
            "kotlin/collections/MutableSet",
        ),
        (
            "java/util/ListIterator",
            "kotlin/collections/ListIterator",
            "kotlin/collections/MutableListIterator",
        ),
        (
            "java/util/Map",
            "kotlin/collections/Map",
            "kotlin/collections/MutableMap",
        ),
        (
            "java/util/Map.Entry",
            "kotlin/collections/Map.Entry",
            "kotlin/collections/MutableMap.MutableEntry",
        ),
    ] {
        add(&mut m, cid(java), cid(read_only));
        m.kotlin_to_java
            .insert(cid(mutable).as_fq_name(), cid(java));
    }
    for (wrapper, primitive) in PRIMITIVES {
        add(
            &mut m,
            cid(&format!("java/lang/{wrapper}")),
            cid(&format!("kotlin/{primitive}")),
        );
    }
    // CompanionObjectMapping: number types, String, Boolean, Enum.
    for name in [
        "Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Boolean", "Enum",
    ] {
        add(
            &mut m,
            cid(&format!("kotlin/jvm/internal/{name}CompanionObject")),
            cid(&format!("kotlin/{name}.Companion")),
        );
    }
    for i in 0..BIG_ARITY {
        add(
            &mut m,
            cid(&format!("kotlin/jvm/functions/Function{i}")),
            cid(&format!("kotlin/Function{i}")),
        );
        m.kotlin_to_java.insert(
            FqName::parse(&format!("kotlin.reflect.KFunction{i}")),
            cid("kotlin/reflect/KFunction"),
        );
    }
    for i in 0..BIG_ARITY - 1 {
        m.kotlin_to_java.insert(
            FqName::parse(&format!("kotlin.reflect.KSuspendFunction{i}")),
            cid("kotlin/reflect/KFunction"),
        );
    }
    for (kotlin, java) in [
        ("AtomicInt", "AtomicInteger"),
        ("AtomicLong", "AtomicLong"),
        ("AtomicBoolean", "AtomicBoolean"),
        ("AtomicReference", "AtomicReference"),
        ("AtomicIntArray", "AtomicIntegerArray"),
        ("AtomicLongArray", "AtomicLongArray"),
        ("AtomicArray", "AtomicReferenceArray"),
    ] {
        m.kotlin_to_java.insert(
            FqName::parse(&format!("kotlin.concurrent.atomics.{kotlin}")),
            cid(&format!("java/util/concurrent/atomic/{java}")),
        );
    }
    m.kotlin_to_java
        .insert(FqName::parse("kotlin.Nothing"), cid("java/lang/Void"));
    m
});

/// `JavaToKotlinClassMap.mapJavaToKotlin`.
pub(crate) fn map_java_to_kotlin(fq_name: FqName) -> Option<ClassId> {
    CLASS_MAPS.java_to_kotlin.get(&fq_name).copied()
}

/// Java classes (mapped from Kotlin by `JavaToKotlinClassMap.mapKotlinToJava`) that implement
/// `java.io.Serializable` in the JDK. Upstream asks the compiler's own JVM by reflection
/// (`Class.forName(..).isAssignableFrom`); the answer is fixed for the JDK classes that can occur.
const SERIALIZABLE_JAVA_CLASSES: &[&str] = &[
    "java/lang/String",
    "java/lang/Throwable",
    "java/lang/Number",
    "java/lang/Enum",
    "java/lang/Boolean",
    "java/lang/Character",
    "java/lang/Byte",
    "java/lang/Short",
    "java/lang/Integer",
    "java/lang/Float",
    "java/lang/Long",
    "java/lang/Double",
    "java/util/concurrent/atomic/AtomicInteger",
    "java/util/concurrent/atomic/AtomicLong",
    "java/util/concurrent/atomic/AtomicBoolean",
    "java/util/concurrent/atomic/AtomicReference",
    "java/util/concurrent/atomic/AtomicIntegerArray",
    "java/util/concurrent/atomic/AtomicLongArray",
    "java/util/concurrent/atomic/AtomicReferenceArray",
];

static SERIALIZABLE: LazyLock<FxHashSet<ClassId>> =
    LazyLock::new(|| SERIALIZABLE_JAVA_CLASSES.iter().map(|s| cid(s)).collect());

const PRIMITIVE_ARRAYS: [&str; 8] = [
    "BooleanArray",
    "CharArray",
    "ByteArray",
    "ShortArray",
    "IntArray",
    "FloatArray",
    "LongArray",
    "DoubleArray",
];

/// `JvmBuiltInsSignatures.isSerializableInJava`.
pub(crate) fn is_serializable_in_java(class_id: ClassId) -> bool {
    if is_array_or_primitive_array(class_id) {
        return true;
    }
    let fq = class_id.as_fq_name();
    let java = if is_kotlin_function_with_big_arity(fq) {
        return false; // kotlin.jvm.functions.FunctionN / kotlin.reflect.KFunction are interfaces
    } else {
        CLASS_MAPS.kotlin_to_java.get(&fq)
    };
    java.is_some_and(|j| SERIALIZABLE.contains(j))
}

fn is_kotlin_function_with_big_arity(fq: FqName) -> bool {
    let s = fq.as_string();
    for (prefix, cutoff) in [
        ("kotlin.Function", BIG_ARITY),
        ("kotlin.coroutines.SuspendFunction", BIG_ARITY - 1),
        ("kotlin.reflect.KFunction", BIG_ARITY),
        ("kotlin.reflect.KSuspendFunction", BIG_ARITY - 1),
    ] {
        if let Some(arity) = s.strip_prefix(prefix) {
            if !arity.starts_with('0') && arity.parse::<usize>().is_ok_and(|a| a >= cutoff) {
                return true;
            }
        }
    }
    false
}

/// `JvmBuiltInsSignatures.isArrayOrPrimitiveArray`.
pub(crate) fn is_array_or_primitive_array(class_id: ClassId) -> bool {
    class_id.package() == FqName::ROOT.child(Name::new("kotlin"))
        && !class_id.is_nested()
        && (class_id.short_name().as_str() == "Array"
            || PRIMITIVE_ARRAYS.contains(&class_id.short_name().as_str()))
}

/// `ClassMapperLite.mapClass`: class id string (`org/foo/Bar.Inner`) -> JVM descriptor.
pub(crate) fn map_class(class_id: &str) -> String {
    static MAP: LazyLock<FxHashMap<String, String>> = LazyLock::new(|| {
        let mut m = FxHashMap::default();
        for (kotlin, desc) in [
            ("Boolean", "Z"),
            ("Char", "C"),
            ("Byte", "B"),
            ("Short", "S"),
            ("Int", "I"),
            ("Float", "F"),
            ("Long", "J"),
            ("Double", "D"),
        ] {
            m.insert(format!("kotlin/{kotlin}"), desc.to_string());
            m.insert(format!("kotlin/{kotlin}Array"), format!("[{desc}"));
        }
        m.insert("kotlin/Unit".into(), "V".into());
        let mut add = |k: &str, j: &str| {
            m.insert(format!("kotlin/{k}"), format!("L{j};"));
        };
        add("Any", "java/lang/Object");
        add("Nothing", "java/lang/Void");
        add("Annotation", "java/lang/annotation/Annotation");
        for k in [
            "String",
            "CharSequence",
            "Throwable",
            "Cloneable",
            "Number",
            "Comparable",
            "Enum",
        ] {
            add(k, &format!("java/lang/{k}"));
        }
        for k in [
            "Iterator",
            "Collection",
            "List",
            "Set",
            "Map",
            "ListIterator",
        ] {
            add(&format!("collections/{k}"), &format!("java/util/{k}"));
            add(
                &format!("collections/Mutable{k}"),
                &format!("java/util/{k}"),
            );
        }
        add("collections/Iterable", "java/lang/Iterable");
        add("collections/MutableIterable", "java/lang/Iterable");
        add("collections/Map.Entry", "java/util/Map$Entry");
        add("collections/MutableMap.MutableEntry", "java/util/Map$Entry");
        for i in 0..=22 {
            add(
                &format!("Function{i}"),
                &format!("kotlin/jvm/functions/Function{i}"),
            );
            add(&format!("reflect/KFunction{i}"), "kotlin/reflect/KFunction");
        }
        for k in [
            "Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Enum",
        ] {
            add(
                &format!("{k}.Companion"),
                &format!("kotlin/jvm/internal/{k}CompanionObject"),
            );
        }
        m
    });
    match MAP.get(class_id) {
        Some(d) => d.clone(),
        None => format!("L{};", class_id.replace('.', "$")),
    }
}

/// `SpecialJvmAnnotations.SPECIAL_ANNOTATIONS`.
pub(crate) fn is_special_annotation(class_id: ClassId) -> bool {
    static SPECIAL: LazyLock<FxHashSet<ClassId>> = LazyLock::new(|| {
        [
            "kotlin/Metadata",
            "org/jetbrains/annotations/NotNull",
            "org/jetbrains/annotations/Nullable",
            "java/lang/annotation/Target",
            "java/lang/annotation/Retention",
            "java/lang/annotation/Documented",
        ]
        .iter()
        .map(|s| cid(s))
        .collect()
    });
    SPECIAL.contains(&class_id)
}

/// `JvmAbi.REPEATABLE_ANNOTATION_CONTAINER_NAME`.
pub(crate) const REPEATABLE_ANNOTATION_CONTAINER_NAME: &str = "Container";
/// `JvmAbi.REPEATABLE_ANNOTATION_CONTAINER_META_ANNOTATION` as a descriptor.
pub(crate) const REPEATABLE_CONTAINER_META_ANNOTATION_DESC: &str =
    "Lkotlin/jvm/internal/RepeatableContainer;";
/// `JvmAbi.DELEGATED_PROPERTY_NAME_SUFFIX`.
pub(crate) const DELEGATED_PROPERTY_NAME_SUFFIX: &str = "$delegate";
/// `JvmAbi.DEFAULT_IMPLS_CLASS_NAME`.
pub(crate) const DEFAULT_IMPLS_CLASS_NAME: &str = "DefaultImpls";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings() {
        assert_eq!(map_class("kotlin/Int"), "I");
        assert_eq!(
            map_class("kotlin/collections/Map.Entry"),
            "Ljava/util/Map$Entry;"
        );
        assert_eq!(map_class("a/B.C"), "La/B$C;");
        assert_eq!(
            map_java_to_kotlin(FqName::parse("java.lang.String")),
            Some(cid("kotlin/String"))
        );
        assert_eq!(
            map_java_to_kotlin(FqName::parse("java.util.Map.Entry")),
            Some(cid("kotlin/collections/Map.Entry"))
        );
        assert!(is_serializable_in_java(cid("kotlin/String")));
        assert!(is_serializable_in_java(cid("kotlin/IntArray")));
        assert!(!is_serializable_in_java(cid("kotlin/Any")));
        assert!(!is_serializable_in_java(cid("kotlin/collections/List")));
        let info = InnerClassesInfo::new(&[]);
        assert_eq!(
            info.resolve_kotlin_name_by_type("[[I"),
            Some(cid("kotlin/IntArray"))
        );
        assert_eq!(
            info.resolve_kotlin_name_by_type("Ljava/lang/Integer;"),
            Some(cid("kotlin/Int"))
        );
        assert_eq!(info.resolve_name_by_internal_name("a/b/C"), cid("a/b/C"));
        // Without InnerClasses info, `$` stays part of the simple name.
        assert_eq!(info.resolve_name_by_internal_name("a/B$C"), cid("a/B$C"));
    }
}
