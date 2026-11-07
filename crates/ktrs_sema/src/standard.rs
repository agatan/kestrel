//! Port of core/names/src/org/jetbrains/kotlin/name/StandardClassIds.kt (and the builtin
//! `FunctionTypeKind`s of core/compiler.common/src/org/jetbrains/kotlin/builtins/functions/
//! FunctionTypeKind.kt) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Class ids are interned at first use and cached in a process-wide table, so hot paths
//! (`isAnyConstructor`, `isNothingConstructor`, ...) compare plain `u32`s.

use std::sync::LazyLock;

use rustc_hash::FxHashMap;

use crate::name::{ClassId, FqName, Name};

/// `StandardClassIds`. Field names are the snake_case forms of the upstream properties.
pub struct StandardClassIds {
    pub base_kotlin_package: FqName,
    pub base_reflect_package: FqName,
    pub base_collections_package: FqName,
    pub base_sequences_package: FqName,
    pub base_ranges_package: FqName,
    pub base_jvm_package: FqName,
    pub base_annotation_package: FqName,
    pub base_internal_package: FqName,
    pub base_coroutines_package: FqName,
    pub base_enums_package: FqName,

    pub nothing: ClassId,
    pub unit: ClassId,
    pub any: ClassId,
    pub non_error: ClassId,
    pub rich_error: ClassId,
    pub enum_: ClassId,
    pub annotation: ClassId,
    pub array: ClassId,

    pub boolean: ClassId,
    pub char: ClassId,
    pub byte: ClassId,
    pub short: ClassId,
    pub int: ClassId,
    pub long: ClassId,
    pub float: ClassId,
    pub double: ClassId,

    pub ubyte: ClassId,
    pub ushort: ClassId,
    pub uint: ClassId,
    pub ulong: ClassId,

    pub char_sequence: ClassId,
    pub string: ClassId,
    pub throwable: ClassId,
    pub cloneable: ClassId,

    pub kproperty: ClassId,
    pub kmutable_property: ClassId,
    pub kproperty0: ClassId,
    pub kmutable_property0: ClassId,
    pub kproperty1: ClassId,
    pub kmutable_property1: ClassId,
    pub kproperty2: ClassId,
    pub kmutable_property2: ClassId,
    pub kfunction: ClassId,
    pub kclass: ClassId,
    pub kcallable: ClassId,
    pub ktype: ClassId,

    pub sequence: ClassId,
    pub comparable: ClassId,
    pub number: ClassId,
    pub function: ClassId,
    pub suspend_function: ClassId,

    pub primitive_types: [ClassId; 8],
    pub signed_integer_types: [ClassId; 4],
    pub unsigned_types: [ClassId; 4],
    /// `primitiveArrayTypeByElementType` (element -> `XArray`).
    pub primitive_array_type_by_element_type: FxHashMap<ClassId, ClassId>,
    pub unsigned_array_type_by_element_type: FxHashMap<ClassId, ClassId>,

    pub continuation: ClassId,
    pub coroutine_context: ClassId,

    pub iterator: ClassId,
    pub iterable: ClassId,
    pub collection: ClassId,
    pub list: ClassId,
    pub list_iterator: ClassId,
    pub set: ClassId,
    pub map: ClassId,
    pub abstract_map: ClassId,
    pub mutable_iterator: ClassId,
    pub char_iterator: ClassId,
    pub mutable_iterable: ClassId,
    pub mutable_collection: ClassId,
    pub mutable_list: ClassId,
    pub mutable_list_iterator: ClassId,
    pub mutable_set: ClassId,
    pub mutable_map: ClassId,
    pub map_entry: ClassId,
    pub mutable_map_entry: ClassId,

    pub result: ClassId,
    pub int_range: ClassId,
    pub long_range: ClassId,
    pub char_range: ClassId,
    pub annotation_retention: ClassId,
    pub annotation_target: ClassId,
    pub deprecation_level: ClassId,
    pub enum_entries: ClassId,

    pub annotations: StandardAnnotationClassIds,
    pub collections: StandardCollections,
}

/// `StandardClassIds.Annotations` (the subset the type system and resolver use).
pub struct StandardAnnotationClassIds {
    pub suppress: ClassId,
    pub published_api: ClassId,
    pub since_kotlin: ClassId,
    pub extension_function_type: ClassId,
    pub context_function_type_params: ClassId,
    pub deprecated: ClassId,
    pub deprecated_since_kotlin: ClassId,
    pub dsl_marker: ClassId,
    pub low_priority_in_overload_resolution: ClassId,
    pub hides_members: ClassId,
    pub retention: ClassId,
    pub target: ClassId,
    pub repeatable: ClassId,
    pub must_be_documented: ClassId,
    pub volatile: ClassId,
    pub enhanced_nullability: ClassId,
    pub no_infer: ClassId,
    pub exact: ClassId,
    pub only_input_types: ClassId,
    pub unsafe_variance: ClassId,
    pub inline_only: ClassId,
    pub jvm_static: ClassId,
    pub jvm_name: ClassId,
    pub jvm_inline: ClassId,
    pub restricts_suspension: ClassId,
    pub was_experimental: ClassId,
    pub parameter_name: ClassId,
}

/// `StandardClassIds.Collections`.
pub struct StandardCollections {
    pub base_collection_to_mutable_equivalent: FxHashMap<ClassId, ClassId>,
    pub mutable_collection_to_base_collection: FxHashMap<ClassId, ClassId>,
}

fn pkg(s: &str) -> FqName {
    FqName::parse(s)
}

fn id(package: FqName, name: &str) -> ClassId {
    ClassId::top_level(package, Name::identifier(name))
}

static STANDARD_CLASS_IDS: LazyLock<StandardClassIds> = LazyLock::new(|| {
    let kotlin = pkg("kotlin");
    let reflect = pkg("kotlin.reflect");
    let collections = pkg("kotlin.collections");
    let sequences = pkg("kotlin.sequences");
    let ranges = pkg("kotlin.ranges");
    let jvm = pkg("kotlin.jvm");
    let jvm_internal = pkg("kotlin.jvm.internal");
    let annotation = pkg("kotlin.annotation");
    let internal = pkg("kotlin.internal");
    let coroutines = pkg("kotlin.coroutines");
    let enums = pkg("kotlin.enums");
    let concurrent = pkg("kotlin.concurrent");

    let base = |n: &str| id(kotlin, n);
    let boolean = base("Boolean");
    let char = base("Char");
    let byte = base("Byte");
    let short = base("Short");
    let int = base("Int");
    let long = base("Long");
    let float = base("Float");
    let double = base("Double");
    let ubyte = base("UByte");
    let ushort = base("UShort");
    let uint = base("UInt");
    let ulong = base("ULong");
    let primitive_types = [boolean, char, byte, short, int, long, float, double];
    let unsigned_types = [ubyte, ushort, uint, ulong];
    let array_of = |e: ClassId| id(kotlin, &format!("{}Array", e.short_name().as_str()));

    let iterable = id(collections, "Iterable");
    let iterator = id(collections, "Iterator");
    let list_iterator = id(collections, "ListIterator");
    let list = id(collections, "List");
    let collection = id(collections, "Collection");
    let set = id(collections, "Set");
    let map = id(collections, "Map");
    let map_entry = map.nested(Name::identifier("Entry"));
    let mutable_iterable = id(collections, "MutableIterable");
    let mutable_iterator = id(collections, "MutableIterator");
    let mutable_list_iterator = id(collections, "MutableListIterator");
    let mutable_list = id(collections, "MutableList");
    let mutable_collection = id(collections, "MutableCollection");
    let mutable_set = id(collections, "MutableSet");
    let mutable_map = id(collections, "MutableMap");
    let mutable_map_entry = mutable_map.nested(Name::identifier("MutableEntry"));
    let base_to_mutable: FxHashMap<ClassId, ClassId> = [
        (iterable, mutable_iterable),
        (iterator, mutable_iterator),
        (list_iterator, mutable_list_iterator),
        (list, mutable_list),
        (collection, mutable_collection),
        (set, mutable_set),
        (map, mutable_map),
        (map_entry, mutable_map_entry),
    ]
    .into_iter()
    .collect();
    let mutable_to_base = base_to_mutable.iter().map(|(k, v)| (*v, *k)).collect();

    StandardClassIds {
        base_kotlin_package: kotlin,
        base_reflect_package: reflect,
        base_collections_package: collections,
        base_sequences_package: sequences,
        base_ranges_package: ranges,
        base_jvm_package: jvm,
        base_annotation_package: annotation,
        base_internal_package: internal,
        base_coroutines_package: coroutines,
        base_enums_package: enums,

        nothing: base("Nothing"),
        unit: base("Unit"),
        any: base("Any"),
        non_error: base("NonError"),
        rich_error: base("RichError"),
        enum_: base("Enum"),
        annotation: base("Annotation"),
        array: base("Array"),
        boolean,
        char,
        byte,
        short,
        int,
        long,
        float,
        double,
        ubyte,
        ushort,
        uint,
        ulong,
        char_sequence: base("CharSequence"),
        string: base("String"),
        throwable: base("Throwable"),
        cloneable: base("Cloneable"),

        kproperty: id(reflect, "KProperty"),
        kmutable_property: id(reflect, "KMutableProperty"),
        kproperty0: id(reflect, "KProperty0"),
        kmutable_property0: id(reflect, "KMutableProperty0"),
        kproperty1: id(reflect, "KProperty1"),
        kmutable_property1: id(reflect, "KMutableProperty1"),
        kproperty2: id(reflect, "KProperty2"),
        kmutable_property2: id(reflect, "KMutableProperty2"),
        kfunction: id(reflect, "KFunction"),
        kclass: id(reflect, "KClass"),
        kcallable: id(reflect, "KCallable"),
        ktype: id(reflect, "KType"),

        sequence: id(sequences, "Sequence"),
        comparable: base("Comparable"),
        number: base("Number"),
        function: base("Function"),
        suspend_function: id(coroutines, "SuspendFunction"),

        primitive_types,
        signed_integer_types: [byte, short, int, long],
        unsigned_types,
        primitive_array_type_by_element_type: primitive_types.iter().map(|&e| (e, array_of(e))).collect(),
        unsigned_array_type_by_element_type: unsigned_types.iter().map(|&e| (e, array_of(e))).collect(),

        continuation: id(coroutines, "Continuation"),
        coroutine_context: id(coroutines, "CoroutineContext"),

        iterator,
        iterable,
        collection,
        list,
        list_iterator,
        set,
        map,
        abstract_map: id(collections, "AbstractMap"),
        mutable_iterator,
        char_iterator: id(collections, "CharIterator"),
        mutable_iterable,
        mutable_collection,
        mutable_list,
        mutable_list_iterator,
        mutable_set,
        mutable_map,
        map_entry,
        mutable_map_entry,

        result: base("Result"),
        int_range: id(ranges, "IntRange"),
        long_range: id(ranges, "LongRange"),
        char_range: id(ranges, "CharRange"),
        annotation_retention: id(annotation, "AnnotationRetention"),
        annotation_target: id(annotation, "AnnotationTarget"),
        deprecation_level: base("DeprecationLevel"),
        enum_entries: id(enums, "EnumEntries"),

        annotations: StandardAnnotationClassIds {
            suppress: base("Suppress"),
            published_api: base("PublishedApi"),
            since_kotlin: base("SinceKotlin"),
            extension_function_type: base("ExtensionFunctionType"),
            context_function_type_params: base("ContextFunctionTypeParams"),
            deprecated: base("Deprecated"),
            deprecated_since_kotlin: base("DeprecatedSinceKotlin"),
            dsl_marker: base("DslMarker"),
            low_priority_in_overload_resolution: id(internal, "LowPriorityInOverloadResolution"),
            hides_members: id(internal, "HidesMembers"),
            retention: id(annotation, "Retention"),
            target: id(annotation, "Target"),
            repeatable: id(annotation, "Repeatable"),
            must_be_documented: id(annotation, "MustBeDocumented"),
            volatile: id(concurrent, "Volatile"),
            enhanced_nullability: id(jvm_internal, "EnhancedNullability"),
            no_infer: id(internal, "NoInfer"),
            exact: id(internal, "Exact"),
            only_input_types: id(internal, "OnlyInputTypes"),
            unsafe_variance: base("UnsafeVariance"),
            inline_only: id(internal, "InlineOnly"),
            jvm_static: id(jvm, "JvmStatic"),
            jvm_name: id(jvm, "JvmName"),
            jvm_inline: id(jvm, "JvmInline"),
            restricts_suspension: id(coroutines, "RestrictsSuspension"),
            was_experimental: base("WasExperimental"),
            parameter_name: base("ParameterName"),
        },
        collections: StandardCollections {
            base_collection_to_mutable_equivalent: base_to_mutable,
            mutable_collection_to_base_collection: mutable_to_base,
        },
    }
});

/// The process-wide `StandardClassIds` table.
#[inline]
pub fn standard_class_ids() -> &'static StandardClassIds {
    &STANDARD_CLASS_IDS
}

impl StandardClassIds {
    /// `StandardClassIds.FunctionN(n)`.
    pub fn function_n(&self, n: usize) -> ClassId {
        FunctionTypeKind::Function.numbered_class_id(n)
    }
    /// `StandardClassIds.SuspendFunctionN(n)`.
    pub fn suspend_function_n(&self, n: usize) -> ClassId {
        FunctionTypeKind::SuspendFunction.numbered_class_id(n)
    }
    /// `StandardClassIds.KFunctionN(n)`.
    pub fn kfunction_n(&self, n: usize) -> ClassId {
        FunctionTypeKind::KFunction.numbered_class_id(n)
    }
    /// `StandardClassIds.KSuspendFunctionN(n)`.
    pub fn ksuspend_function_n(&self, n: usize) -> ClassId {
        FunctionTypeKind::KSuspendFunction.numbered_class_id(n)
    }
    pub fn is_primitive_type(&self, id: ClassId) -> bool {
        self.primitive_types.contains(&id)
    }
    pub fn is_unsigned_type(&self, id: ClassId) -> bool {
        self.unsigned_types.contains(&id)
    }
    /// `PRIMITIVE_NUMBER_CLASS_IDS` (fir/tree Primitives.kt): Double, Float, Long, Int, Short, Byte.
    pub fn is_primitive_number_type(&self, id: ClassId) -> bool {
        id == self.double || id == self.float || id == self.long || id == self.int || id == self.short || id == self.byte
    }
    /// `PRIMITIVE_UNSIGNED_NUMBER_CLASS_IDS`: ULong, UInt, UShort, UByte.
    pub fn is_primitive_unsigned_number_type(&self, id: ClassId) -> bool {
        self.is_unsigned_type(id)
    }
}

/// Builtin `FunctionTypeKind`s. Plugin-provided kinds (e.g. Compose's `@Composable`
/// function types registered through `FirFunctionTypeKindService`) are not modeled yet.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FunctionTypeKind {
    Function,
    SuspendFunction,
    KFunction,
    KSuspendFunction,
}

impl FunctionTypeKind {
    pub const DEFAULT_MAX_ARITY: usize = 254;

    pub fn package_fq_name(self) -> FqName {
        let ids = standard_class_ids();
        match self {
            FunctionTypeKind::Function => ids.base_kotlin_package,
            FunctionTypeKind::SuspendFunction => ids.base_coroutines_package,
            FunctionTypeKind::KFunction | FunctionTypeKind::KSuspendFunction => ids.base_reflect_package,
        }
    }
    pub fn class_name_prefix(self) -> &'static str {
        match self {
            FunctionTypeKind::Function => "Function",
            FunctionTypeKind::SuspendFunction => "SuspendFunction",
            FunctionTypeKind::KFunction => "KFunction",
            FunctionTypeKind::KSuspendFunction => "KSuspendFunction",
        }
    }
    pub fn is_reflect_type(self) -> bool {
        matches!(self, FunctionTypeKind::KFunction | FunctionTypeKind::KSuspendFunction)
    }
    pub fn is_inlineable(self) -> bool {
        !self.is_reflect_type()
    }
    pub fn max_arity(self) -> usize {
        match self {
            FunctionTypeKind::Function | FunctionTypeKind::KFunction => Self::DEFAULT_MAX_ARITY,
            FunctionTypeKind::SuspendFunction | FunctionTypeKind::KSuspendFunction => Self::DEFAULT_MAX_ARITY - 1,
        }
    }
    pub fn non_reflect_kind(self) -> FunctionTypeKind {
        match self {
            FunctionTypeKind::KFunction => FunctionTypeKind::Function,
            FunctionTypeKind::KSuspendFunction => FunctionTypeKind::SuspendFunction,
            k => k,
        }
    }
    pub fn reflect_kind(self) -> FunctionTypeKind {
        match self {
            FunctionTypeKind::Function => FunctionTypeKind::KFunction,
            FunctionTypeKind::SuspendFunction => FunctionTypeKind::KSuspendFunction,
            k => k,
        }
    }
    pub fn numbered_class_name(self, arity: usize) -> Name {
        Name::identifier(&format!("{}{}", self.class_name_prefix(), arity))
    }
    pub fn numbered_class_id(self, arity: usize) -> ClassId {
        ClassId::top_level(self.package_fq_name(), self.numbered_class_name(arity))
    }

    /// `ClassId.functionTypeKind(session)` (`FunctionTypeKindExtractor.getFunctionalClassKindWithArity`)
    /// restricted to builtin kinds: package of the kind and short name `<prefix><digits>`.
    pub fn of_class_id(class_id: ClassId) -> Option<FunctionTypeKind> {
        let ids = standard_class_ids();
        let package = class_id.package();
        let name = class_id.short_name().as_str();
        let candidates: &[FunctionTypeKind] = if package == ids.base_kotlin_package {
            &[FunctionTypeKind::Function]
        } else if package == ids.base_coroutines_package {
            &[FunctionTypeKind::SuspendFunction]
        } else if package == ids.base_reflect_package {
            &[FunctionTypeKind::KFunction, FunctionTypeKind::KSuspendFunction]
        } else {
            return None;
        };
        for &kind in candidates {
            if let Some(arity) = name.strip_prefix(kind.class_name_prefix()) {
                if !arity.is_empty() && arity.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(kind);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        let ids = standard_class_ids();
        assert_eq!(ids.any.as_string(), "kotlin/Any");
        assert_eq!(ids.mutable_map_entry.as_string(), "kotlin/collections/MutableMap.MutableEntry");
        assert_eq!(ids.primitive_array_type_by_element_type[&ids.int].as_string(), "kotlin/IntArray");
        assert_eq!(ids.unsigned_array_type_by_element_type[&ids.uint].as_string(), "kotlin/UIntArray");
        assert_eq!(ids.collections.mutable_collection_to_base_collection[&ids.mutable_list], ids.list);
        assert_eq!(ids.function_n(2).as_string(), "kotlin/Function2");
        assert_eq!(ids.suspend_function_n(0).as_string(), "kotlin/coroutines/SuspendFunction0");
    }

    #[test]
    fn function_kinds() {
        let ids = standard_class_ids();
        assert_eq!(FunctionTypeKind::of_class_id(ids.function_n(3)), Some(FunctionTypeKind::Function));
        assert_eq!(FunctionTypeKind::of_class_id(ids.ksuspend_function_n(1)), Some(FunctionTypeKind::KSuspendFunction));
        assert_eq!(FunctionTypeKind::of_class_id(ids.kfunction_n(1)), Some(FunctionTypeKind::KFunction));
        assert_eq!(FunctionTypeKind::of_class_id(ids.function), None);
        assert_eq!(FunctionTypeKind::of_class_id(ids.kfunction), None);
        assert_eq!(FunctionTypeKind::of_class_id(ids.string), None);
    }
}
