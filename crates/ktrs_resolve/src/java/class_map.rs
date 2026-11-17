//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/builtins/jvm/JavaToKotlinClassMap.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The `FqNameUnsafe`-keyed maps of upstream are keyed by `FqName` here (ktrs has no unsafe
//! names); the `ClassId`-keyed mutability maps are kept as they are.

use std::sync::LazyLock;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::name::{ClassId, FqName, Name};

/// `JavaToKotlinClassMap.PlatformMutabilityMapping`.
#[derive(Clone, Copy, Debug)]
pub struct PlatformMutabilityMapping {
    pub java_class: ClassId,
    pub kotlin_read_only: ClassId,
    pub kotlin_mutable: ClassId,
}

/// `JavaToKotlinClassMap`.
pub struct JavaToKotlinClassMap {
    java_to_kotlin: FxHashMap<FqName, ClassId>,
    kotlin_to_java: FxHashMap<FqName, ClassId>,
    mutable_to_read_only: FxHashMap<FqName, FqName>,
    read_only_to_mutable: FxHashMap<FqName, FqName>,
    mutable_to_read_only_class_id: FxHashMap<ClassId, ClassId>,
    read_only_to_mutable_class_id: FxHashMap<ClassId, ClassId>,
    mapped_kotlin_class_fq_names: FxHashSet<FqName>,
    /// `getReadOnlyAsJava()`, and the short names of its classes.
    read_only_java: FxHashSet<FqName>,
    read_only_java_short_names: FxHashSet<Name>,
    pub mutability_mappings: Vec<PlatformMutabilityMapping>,
    function_n_class_id: ClassId,
    k_function_class_id: ClassId,
    k_class_class_id: ClassId,
    class_class_id: ClassId,
}

/// `BuiltInFunctionArity.BIG_ARITY`.
const BIG_ARITY: u32 = 23;
const NUMBERED_FUNCTION_PREFIX: &str = "kotlin.Function";
const NUMBERED_K_FUNCTION_PREFIX: &str = "kotlin.reflect.KFunction";
const NUMBERED_SUSPEND_FUNCTION_PREFIX: &str = "kotlin.coroutines.SuspendFunction";
const NUMBERED_K_SUSPEND_FUNCTION_PREFIX: &str = "kotlin.reflect.KSuspendFunction";

fn cid(s: &str) -> ClassId {
    ClassId::from_string(s)
}

static MAP: LazyLock<JavaToKotlinClassMap> = LazyLock::new(JavaToKotlinClassMap::build);

/// The process-wide `JavaToKotlinClassMap` object.
pub fn java_to_kotlin_class_map() -> &'static JavaToKotlinClassMap {
    &MAP
}

impl JavaToKotlinClassMap {
    fn build() -> JavaToKotlinClassMap {
        let mut m = JavaToKotlinClassMap {
            java_to_kotlin: FxHashMap::default(),
            kotlin_to_java: FxHashMap::default(),
            mutable_to_read_only: FxHashMap::default(),
            read_only_to_mutable: FxHashMap::default(),
            mutable_to_read_only_class_id: FxHashMap::default(),
            read_only_to_mutable_class_id: FxHashMap::default(),
            mapped_kotlin_class_fq_names: FxHashSet::default(),
            read_only_java: FxHashSet::default(),
            read_only_java_short_names: FxHashSet::default(),
            mutability_mappings: Vec::new(),
            function_n_class_id: cid("kotlin/jvm/functions/FunctionN"),
            k_function_class_id: cid("kotlin/reflect/KFunction"),
            k_class_class_id: cid("kotlin/reflect/KClass"),
            class_class_id: cid("java/lang/Class"),
        };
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
            m.add(cid(java), cid(kotlin));
        }
        for (java, read_only, mutable) in [
            ("java/lang/Iterable", "kotlin/collections/Iterable", "kotlin/collections/MutableIterable"),
            ("java/util/Iterator", "kotlin/collections/Iterator", "kotlin/collections/MutableIterator"),
            (
                "java/util/Collection",
                "kotlin/collections/Collection",
                "kotlin/collections/MutableCollection",
            ),
            ("java/util/List", "kotlin/collections/List", "kotlin/collections/MutableList"),
            ("java/util/Set", "kotlin/collections/Set", "kotlin/collections/MutableSet"),
            (
                "java/util/ListIterator",
                "kotlin/collections/ListIterator",
                "kotlin/collections/MutableListIterator",
            ),
            ("java/util/Map", "kotlin/collections/Map", "kotlin/collections/MutableMap"),
            (
                "java/util/Map.Entry",
                "kotlin/collections/Map.Entry",
                "kotlin/collections/MutableMap.MutableEntry",
            ),
        ] {
            let mapping = PlatformMutabilityMapping {
                java_class: cid(java),
                kotlin_read_only: cid(read_only),
                kotlin_mutable: cid(mutable),
            };
            m.mutability_mappings.push(mapping);
            m.add_mapping(mapping);
        }
        // JvmPrimitiveType.values(): wrapper -> primitive.
        for (wrapper, primitive) in [
            ("Boolean", "Boolean"),
            ("Character", "Char"),
            ("Byte", "Byte"),
            ("Short", "Short"),
            ("Integer", "Int"),
            ("Float", "Float"),
            ("Long", "Long"),
            ("Double", "Double"),
        ] {
            m.add(cid(&format!("java/lang/{wrapper}")), cid(&format!("kotlin/{primitive}")));
        }
        // CompanionObjectMapping.allClassesWithIntrinsicCompanions(): number types, String,
        // Boolean, Enum.
        for name in ["Char", "Byte", "Short", "Int", "Float", "Long", "Double", "String", "Boolean", "Enum"] {
            m.add(
                cid(&format!("kotlin/jvm/internal/{name}CompanionObject")),
                cid(&format!("kotlin/{name}")).nested(Name::new("Companion")),
            );
        }
        for i in 0..BIG_ARITY {
            m.add(cid(&format!("kotlin/jvm/functions/Function{i}")), cid(&format!("kotlin/Function{i}")));
            let k = m.k_function_class_id;
            m.add_kotlin_to_java(FqName::parse(&format!("{NUMBERED_K_FUNCTION_PREFIX}{i}")), k);
        }
        for i in 0..BIG_ARITY - 1 {
            let k = m.k_function_class_id;
            m.add_kotlin_to_java(FqName::parse(&format!("{NUMBERED_K_SUSPEND_FUNCTION_PREFIX}{i}")), k);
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
            m.add_kotlin_to_java(
                FqName::parse(&format!("kotlin.concurrent.atomics.{kotlin}")),
                cid(&format!("java/util/concurrent/atomic/{java}")),
            );
        }
        m.add_kotlin_to_java(FqName::parse("kotlin.Nothing"), cid("java/lang/Void"));
        m.read_only_java = m.read_only_to_mutable.keys().map(|k| m.kotlin_to_java[k].as_fq_name()).collect();
        m.read_only_java_short_names = m.read_only_java.iter().map(|f| f.short_name()).collect();
        m
    }

    fn add_mapping(&mut self, mapping: PlatformMutabilityMapping) {
        self.add(mapping.java_class, mapping.kotlin_read_only);
        self.add_kotlin_to_java(mapping.kotlin_mutable.as_fq_name(), mapping.java_class);
        self.mutable_to_read_only_class_id
            .insert(mapping.kotlin_mutable, mapping.kotlin_read_only);
        self.read_only_to_mutable_class_id
            .insert(mapping.kotlin_read_only, mapping.kotlin_mutable);
        let read_only = mapping.kotlin_read_only.as_fq_name();
        let mutable = mapping.kotlin_mutable.as_fq_name();
        self.mutable_to_read_only.insert(mutable, read_only);
        self.read_only_to_mutable.insert(read_only, mutable);
    }

    fn add(&mut self, java: ClassId, kotlin: ClassId) {
        self.java_to_kotlin.insert(java.as_fq_name(), kotlin);
        self.add_kotlin_to_java(kotlin.as_fq_name(), java);
    }

    fn add_kotlin_to_java(&mut self, kotlin: FqName, java: ClassId) {
        self.mapped_kotlin_class_fq_names.insert(kotlin);
        self.kotlin_to_java.insert(kotlin, java);
    }

    /// `mapJavaToKotlin`: `java.lang.String` -> `kotlin.String`, `java.util.Map.Entry` ->
    /// `kotlin.collections.Map.Entry`, ...; `None` for unmapped classes.
    pub fn map_java_to_kotlin(&self, fq_name: FqName) -> Option<ClassId> {
        self.java_to_kotlin.get(&fq_name).copied()
    }

    /// `mapJavaToKotlinIncludingClassMapping`: also `java.lang.Class` -> `kotlin.reflect.KClass`.
    pub fn map_java_to_kotlin_including_class_mapping(&self, fq_name: FqName) -> Option<ClassId> {
        if fq_name == self.class_class_id.as_fq_name() {
            return Some(self.k_class_class_id);
        }
        self.map_java_to_kotlin(fq_name)
    }

    /// `mapKotlinToJava`.
    pub fn map_kotlin_to_java(&self, kotlin: FqName) -> Option<ClassId> {
        let s = kotlin.as_string();
        if is_kotlin_function_with_big_arity(&s, NUMBERED_FUNCTION_PREFIX, false)
            || is_kotlin_function_with_big_arity(&s, NUMBERED_SUSPEND_FUNCTION_PREFIX, true)
        {
            return Some(self.function_n_class_id);
        }
        if is_kotlin_function_with_big_arity(&s, NUMBERED_K_FUNCTION_PREFIX, false)
            || is_kotlin_function_with_big_arity(&s, NUMBERED_K_SUSPEND_FUNCTION_PREFIX, true)
        {
            return Some(self.k_function_class_id);
        }
        self.kotlin_to_java.get(&kotlin).copied()
    }

    pub fn is_mapped_kotlin_class(&self, kotlin: ClassId) -> bool {
        self.mapped_kotlin_class_fq_names.contains(&kotlin.as_fq_name())
    }

    pub fn is_java_platform_class(&self, fq_name: FqName) -> bool {
        self.map_java_to_kotlin(fq_name).is_some()
    }

    pub fn mutable_to_read_only_fq_name(&self, fq_name: FqName) -> Option<FqName> {
        self.mutable_to_read_only.get(&fq_name).copied()
    }

    pub fn read_only_to_mutable_fq_name(&self, fq_name: FqName) -> Option<FqName> {
        self.read_only_to_mutable.get(&fq_name).copied()
    }

    pub fn mutable_to_read_only(&self, class_id: ClassId) -> Option<ClassId> {
        self.mutable_to_read_only_class_id.get(&class_id).copied()
    }

    pub fn read_only_to_mutable(&self, class_id: ClassId) -> Option<ClassId> {
        self.read_only_to_mutable_class_id.get(&class_id).copied()
    }

    /// `isMutable(FqNameUnsafe)`.
    pub fn is_mutable(&self, fq_name: FqName) -> bool {
        self.mutable_to_read_only.contains_key(&fq_name)
    }

    /// `isReadOnly(FqNameUnsafe)`.
    pub fn is_read_only(&self, fq_name: FqName) -> bool {
        self.read_only_to_mutable.contains_key(&fq_name)
    }

    /// `getReadOnlyAsJava()`: the Java classes of the mutability mappings.
    pub fn read_only_as_java(&self) -> impl Iterator<Item = FqName> + '_ {
        self.read_only_java.iter().copied()
    }

    /// Whether the FQ name of `id` is one of [`Self::read_only_as_java`] (the FQ name is built only
    /// for classes with one of their short names).
    pub fn is_read_only_as_java(&self, id: ClassId) -> bool {
        self.read_only_java_short_names.contains(&id.short_name()) && self.read_only_java.contains(&id.as_fq_name())
    }
}

/// `isKotlinFunctionWithBigArity`.
fn is_kotlin_function_with_big_arity(fq_name: &str, prefix: &str, is_suspend: bool) -> bool {
    let Some(arity_string) = fq_name.strip_prefix(prefix) else {
        return false;
    };
    if arity_string.starts_with('0') {
        return false;
    }
    let Ok(arity) = arity_string.parse::<u32>() else {
        return false;
    };
    let cut_off = if is_suspend { BIG_ARITY - 1 } else { BIG_ARITY };
    arity >= cut_off
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings() {
        let m = java_to_kotlin_class_map();
        assert_eq!(
            m.map_java_to_kotlin(FqName::parse("java.util.Map.Entry")),
            Some(cid("kotlin/collections/Map.Entry"))
        );
        assert_eq!(m.map_java_to_kotlin(FqName::parse("java.lang.Integer")), Some(cid("kotlin/Int")));
        assert_eq!(m.map_java_to_kotlin(FqName::parse("java.lang.Void")), None);
        assert_eq!(m.map_kotlin_to_java(FqName::parse("kotlin.Nothing")), Some(cid("java/lang/Void")));
        assert_eq!(
            m.map_kotlin_to_java(FqName::parse("kotlin.Function23")),
            Some(cid("kotlin/jvm/functions/FunctionN"))
        );
        assert_eq!(
            m.map_kotlin_to_java(FqName::parse("kotlin.Function22")),
            Some(cid("kotlin/jvm/functions/Function22"))
        );
        assert_eq!(
            m.map_kotlin_to_java(FqName::parse("kotlin.collections.MutableList")),
            Some(cid("java/util/List"))
        );
        assert_eq!(
            m.read_only_to_mutable(cid("kotlin/collections/Map.Entry")),
            Some(cid("kotlin/collections/MutableMap.MutableEntry"))
        );
        assert!(m.is_read_only(FqName::parse("kotlin.collections.List")));
        assert!(m.is_mutable(FqName::parse("kotlin.collections.MutableMap.MutableEntry")));
        let java: FxHashSet<FqName> = m.read_only_as_java().collect();
        assert!(java.contains(&FqName::parse("java.util.Map.Entry")));
        assert_eq!(java.len(), 8);
    }
}
