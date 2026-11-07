//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/scopes/jvm/SignatureUtils.kt
//! (`computeJvmDescriptor`), core/compiler.common.jvm/src/org/jetbrains/kotlin/builtins/jvm/
//! JvmBuiltInsSignatures.kt, the renamed built-ins of core/compiler.common.jvm/src/org/jetbrains/
//! kotlin/load/java/SpecialGenericSignatures.kt and BuiltinSpecialProperties.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.

use std::sync::LazyLock;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, CallableSymbol};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::TypeEnv;

use super::class_map::java_to_kotlin_class_map;

/// `ClassId.internalName` (`JvmClassName.internalNameByClassId(mapKotlinToJava(...) ?: this)`).
pub fn internal_name(id: ClassId) -> String {
    let id = java_to_kotlin_class_map().map_kotlin_to_java(id.as_fq_name()).unwrap_or(id);
    let package = id.package().as_string().replace('.', "/");
    let relative = id.relative().as_string().replace('.', "$");
    if package.is_empty() {
        relative
    } else {
        format!("{package}/{relative}")
    }
}

/// `SignatureBuildingComponents.signature(classId, descriptor)`.
pub fn signature(class: ClassId, descriptor: &str) -> String {
    format!("{}.{descriptor}", internal_name(class))
}

fn primitive_signature(short: &str) -> Option<&'static str> {
    Some(match short {
        "Boolean" => "Z",
        "Byte" => "B",
        "Char" => "C",
        "Short" => "S",
        "Int" => "I",
        "Long" => "J",
        "Float" => "F",
        "Double" => "D",
        "BooleanArray" => "[Z",
        "ByteArray" => "[B",
        "CharArray" => "[C",
        "ShortArray" => "[S",
        "IntArray" => "[I",
        "LongArray" => "[J",
        "FloatArray" => "[F",
        "DoubleArray" => "[D",
        _ => return None,
    })
}

/// `ConeKotlinType.computeJvmDescriptorRepresentation()` (`appendConeType`).
pub fn jvm_descriptor_representation(env: &dyn TypeEnv, t: TypeId) -> String {
    let mut out = String::new();
    append_cone_type(env, t, &mut out, &mut Vec::new());
    out
}

fn append_cone_type(env: &dyn TypeEnv, t: TypeId, out: &mut String, visited: &mut Vec<TypeParamId>) {
    match t.kind() {
        TypeKind::Error { .. } => {}
        TypeKind::Class { class, args, .. } => {
            if class.package().as_string() == "kotlin" && !class.is_nested() {
                if let Some(s) = primitive_signature(class.short_name().as_str()) {
                    out.push_str(s);
                    return;
                }
            }
            let id = java_to_kotlin_class_map().map_kotlin_to_java(class.as_fq_name()).unwrap_or(*class);
            if id == standard_class_ids().array {
                out.push('[');
                for a in args {
                    match a {
                        Projection::Star => out.push('*'),
                        p => append_cone_type(env, p.type_or_none().expect("type projection"), out, visited),
                    }
                }
            } else {
                out.push('L');
                out.push_str(&id.package().as_string().replace('.', "/"));
                out.push('/');
                out.push_str(&id.relative().as_string());
                out.push(';');
            }
        }
        TypeKind::TypeParameter { param, .. } => {
            if !visited.contains(param) {
                visited.push(*param);
                if let Some(b) = env.type_parameter_bounds(*param).first() {
                    append_cone_type(env, *b, out, visited);
                    return;
                }
            }
            out.push_str("Ljava/lang/Object;");
        }
        TypeKind::DefinitelyNotNull { original } => append_cone_type(env, *original, out, visited),
        TypeKind::Flexible { lower, .. } => append_cone_type(env, *lower, out, visited),
        _ => {}
    }
}

/// `FirFunction.computeJvmDescriptor()`.
pub fn compute_jvm_descriptor(env: &dyn TypeEnv, f: CallableSymbol) -> String {
    let d = f.data();
    let mut out = String::new();
    if d.kind == CallableKind::Constructor {
        out.push_str("<init>");
    } else {
        out.push_str(d.id.name.as_str());
    }
    out.push('(');
    if let Some(sig) = d.signature.get() {
        for p in &sig.value_parameters {
            append_cone_type(env, p.ty, &mut out, &mut Vec::new());
        }
    }
    out.push(')');
    let rt = d.return_type.get().copied();
    let is_void = rt.is_none_or(|t| matches!(t.kind(), TypeKind::Class { class, .. } if *class == standard_class_ids().unit));
    if d.kind != CallableKind::Function || is_void {
        out.push('V');
    } else if let Some(t) = rt {
        append_cone_type(env, t, &mut out, &mut Vec::new());
    }
    out
}

/// `FirFunction.computeJvmSignature()`.
pub fn compute_jvm_signature(env: &dyn TypeEnv, f: CallableSymbol) -> Option<String> {
    let class = crate::member_scopes::containing_class_lookup_tag(f)?;
    Some(signature(class, &compute_jvm_descriptor(env, f)))
}

// ----------------------------------------------------------------------------- JvmBuiltInsSignatures

fn in_class(class: &str, sigs: &[&str], out: &mut FxHashSet<String>) {
    for s in sigs {
        out.insert(format!("{class}.{s}"));
    }
}

fn constructors(params: &[&str]) -> Vec<String> {
    params.iter().map(|p| format!("<init>({p})V")).collect()
}

/// `JvmBuiltInsSignatures`.
pub struct JvmBuiltInsSignatures {
    pub drop_list_method_signatures: FxHashSet<String>,
    pub hidden_method_signatures: FxHashSet<String>,
    pub deprecated_list_methods: FxHashSet<String>,
    pub visible_method_signatures: FxHashSet<String>,
    /// `VISIBLE_METHOD_SIGNATURES` in declaration order (for `myCallableNames` of final classes).
    pub visible_method_signatures_list: Vec<String>,
    pub mutable_method_signatures: FxHashSet<String>,
    pub hidden_constructor_signatures: FxHashSet<String>,
    pub visible_constructor_signatures: FxHashSet<String>,
}

pub static JVM_BUILT_INS_SIGNATURES: LazyLock<JvmBuiltInsSignatures> = LazyLock::new(|| {
    let mut drop = FxHashSet::default();
    in_class(
        "java/util/Collection",
        &["toArray()[Ljava/lang/Object;", "toArray([Ljava/lang/Object;)[Ljava/lang/Object;"],
        &mut drop,
    );
    drop.insert("java/lang/annotation/Annotation.annotationType()Ljava/lang/Class;".into());

    let mut hidden = FxHashSet::default();
    in_class("java/lang/Boolean", &["booleanValue()Z"], &mut hidden);
    in_class("java/lang/Character", &["charValue()C"], &mut hidden);
    in_class(
        "java/util/List",
        &["sort(Ljava/util/Comparator;)V", "reversed()Ljava/util/List;"],
        &mut hidden,
    );
    in_class(
        "java/lang/String",
        &[
            "codePointAt(I)I",
            "codePointBefore(I)I",
            "codePointCount(II)I",
            "compareToIgnoreCase(Ljava/lang/String;)I",
            "concat(Ljava/lang/String;)Ljava/lang/String;",
            "contains(Ljava/lang/CharSequence;)Z",
            "contentEquals(Ljava/lang/CharSequence;)Z",
            "contentEquals(Ljava/lang/StringBuffer;)Z",
            "endsWith(Ljava/lang/String;)Z",
            "equalsIgnoreCase(Ljava/lang/String;)Z",
            "getBytes()[B",
            "getBytes(II[BI)V",
            "getBytes(Ljava/lang/String;)[B",
            "getBytes(Ljava/nio/charset/Charset;)[B",
            "getChars(II[CI)V",
            "indexOf(I)I",
            "indexOf(II)I",
            "indexOf(Ljava/lang/String;)I",
            "indexOf(Ljava/lang/String;I)I",
            "intern()Ljava/lang/String;",
            "isEmpty()Z",
            "lastIndexOf(I)I",
            "lastIndexOf(II)I",
            "lastIndexOf(Ljava/lang/String;)I",
            "lastIndexOf(Ljava/lang/String;I)I",
            "matches(Ljava/lang/String;)Z",
            "offsetByCodePoints(II)I",
            "regionMatches(ILjava/lang/String;II)Z",
            "regionMatches(ZILjava/lang/String;II)Z",
            "replaceAll(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            "replace(CC)Ljava/lang/String;",
            "replaceFirst(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            "replace(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;",
            "split(Ljava/lang/String;I)[Ljava/lang/String;",
            "split(Ljava/lang/String;)[Ljava/lang/String;",
            "startsWith(Ljava/lang/String;I)Z",
            "startsWith(Ljava/lang/String;)Z",
            "substring(II)Ljava/lang/String;",
            "substring(I)Ljava/lang/String;",
            "toCharArray()[C",
            "toLowerCase()Ljava/lang/String;",
            "toLowerCase(Ljava/util/Locale;)Ljava/lang/String;",
            "toUpperCase()Ljava/lang/String;",
            "toUpperCase(Ljava/util/Locale;)Ljava/lang/String;",
            "trim()Ljava/lang/String;",
            "isBlank()Z",
            "lines()Ljava/util/stream/Stream;",
            "repeat(I)Ljava/lang/String;",
        ],
        &mut hidden,
    );
    in_class("java/lang/Double", &["isInfinite()Z", "isNaN()Z"], &mut hidden);
    in_class("java/lang/Float", &["isInfinite()Z", "isNaN()Z"], &mut hidden);
    in_class("java/lang/Enum", &["getDeclaringClass()Ljava/lang/Class;", "finalize()V"], &mut hidden);
    in_class("java/lang/CharSequence", &["isEmpty()Z"], &mut hidden);

    let mut deprecated = FxHashSet::default();
    in_class(
        "java/util/List",
        &["getFirst()Ljava/lang/Object;", "getLast()Ljava/lang/Object;"],
        &mut deprecated,
    );

    let visible_groups: &[(&str, &[&str])] = &[
        (
            "java/lang/CharSequence",
            &["codePoints()Ljava/util/stream/IntStream;", "chars()Ljava/util/stream/IntStream;"],
        ),
        ("java/util/Iterator", &["forEachRemaining(Ljava/util/function/Consumer;)V"]),
        (
            "java/lang/Iterable",
            &["forEach(Ljava/util/function/Consumer;)V", "spliterator()Ljava/util/Spliterator;"],
        ),
        (
            "java/lang/Throwable",
            &[
                "setStackTrace([Ljava/lang/StackTraceElement;)V",
                "fillInStackTrace()Ljava/lang/Throwable;",
                "getLocalizedMessage()Ljava/lang/String;",
                "printStackTrace()V",
                "printStackTrace(Ljava/io/PrintStream;)V",
                "printStackTrace(Ljava/io/PrintWriter;)V",
                "getStackTrace()[Ljava/lang/StackTraceElement;",
                "initCause(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
                "getSuppressed()[Ljava/lang/Throwable;",
                "addSuppressed(Ljava/lang/Throwable;)V",
            ],
        ),
        (
            "java/util/Collection",
            &[
                "spliterator()Ljava/util/Spliterator;",
                "parallelStream()Ljava/util/stream/Stream;",
                "stream()Ljava/util/stream/Stream;",
                "removeIf(Ljava/util/function/Predicate;)Z",
            ],
        ),
        (
            "java/util/List",
            &[
                "replaceAll(Ljava/util/function/UnaryOperator;)V",
                "addFirst(Ljava/lang/Object;)V",
                "addLast(Ljava/lang/Object;)V",
                "removeFirst()Ljava/lang/Object;",
                "removeLast()Ljava/lang/Object;",
            ],
        ),
        (
            "java/util/Map",
            &[
                "getOrDefault(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                "forEach(Ljava/util/function/BiConsumer;)V",
                "replaceAll(Ljava/util/function/BiFunction;)V",
                "merge(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                "computeIfPresent(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                "putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                "replace(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z",
                "replace(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                "computeIfAbsent(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;",
                "compute(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            ],
        ),
    ];
    let visible_list: Vec<String> = visible_groups
        .iter()
        .flat_map(|(c, sigs)| sigs.iter().map(move |s| format!("{c}.{s}")))
        .collect();
    let visible: FxHashSet<String> = visible_list.iter().cloned().collect();

    let mut mutable = FxHashSet::default();
    in_class("java/util/Collection", &["removeIf(Ljava/util/function/Predicate;)Z"], &mut mutable);
    in_class(
        "java/util/List",
        &[
            "replaceAll(Ljava/util/function/UnaryOperator;)V",
            "sort(Ljava/util/Comparator;)V",
            "addFirst(Ljava/lang/Object;)V",
            "addLast(Ljava/lang/Object;)V",
            "removeFirst()Ljava/lang/Object;",
            "removeLast()Ljava/lang/Object;",
        ],
        &mut mutable,
    );
    in_class(
        "java/util/Map",
        &[
            "computeIfAbsent(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;",
            "computeIfPresent(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            "compute(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            "merge(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            "putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "remove(Ljava/lang/Object;Ljava/lang/Object;)Z",
            "replaceAll(Ljava/util/function/BiFunction;)V",
            "replace(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            "replace(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z",
        ],
        &mut mutable,
    );

    let mut hidden_ctors = FxHashSet::default();
    for w in ["Boolean", "Byte", "Double", "Float", "Byte", "Integer", "Long", "Short"] {
        for c in constructors(&["Ljava/lang/String;"]) {
            hidden_ctors.insert(format!("java/lang/{w}.{c}"));
        }
    }
    for c in constructors(&["D"]) {
        hidden_ctors.insert(format!("java/lang/Float.{c}"));
    }
    for c in constructors(&[
        "[C",
        "[CII",
        "[III",
        "[BIILjava/lang/String;",
        "[BIILjava/nio/charset/Charset;",
        "[BLjava/lang/String;",
        "[BLjava/nio/charset/Charset;",
        "[BII",
        "[B",
        "Ljava/lang/StringBuffer;",
        "Ljava/lang/StringBuilder;",
    ]) {
        hidden_ctors.insert(format!("java/lang/String.{c}"));
    }
    let mut visible_ctors = FxHashSet::default();
    for c in constructors(&["Ljava/lang/String;Ljava/lang/Throwable;ZZ"]) {
        visible_ctors.insert(format!("java/lang/Throwable.{c}"));
    }

    JvmBuiltInsSignatures {
        drop_list_method_signatures: drop,
        hidden_method_signatures: hidden,
        deprecated_list_methods: deprecated,
        visible_method_signatures: visible,
        visible_method_signatures_list: visible_list,
        mutable_method_signatures: mutable,
        hidden_constructor_signatures: hidden_ctors,
        visible_constructor_signatures: visible_ctors,
    }
});

/// `SpecialGenericSignatures.JVM_SIGNATURES_FOR_RENAMED_BUILT_INS` (`java/lang/Number.intValue()I`, ...).
pub static JVM_SIGNATURES_FOR_RENAMED_BUILT_INS: LazyLock<FxHashSet<String>> = LazyLock::new(|| {
    let a = "java/util/concurrent/atomic/";
    let entries: &[(&str, &str, &str, &str)] = &[
        ("java/lang/Number", "byteValue", "", "B"),
        ("java/lang/Number", "shortValue", "", "S"),
        ("java/lang/Number", "intValue", "", "I"),
        ("java/lang/Number", "longValue", "", "J"),
        ("java/lang/Number", "floatValue", "", "F"),
        ("java/lang/Number", "doubleValue", "", "D"),
        ("java/util/List", "remove", "I", "Ljava/lang/Object;"),
        ("java/lang/CharSequence", "charAt", "I", "C"),
    ];
    let atomics: &[(&str, &str, &str, &str)] = &[
        ("AtomicInteger", "get", "", "I"),
        ("AtomicInteger", "set", "I", "V"),
        ("AtomicInteger", "getAndSet", "I", "I"),
        ("AtomicInteger", "getAndAdd", "I", "I"),
        ("AtomicInteger", "addAndGet", "I", "I"),
        ("AtomicLong", "get", "", "J"),
        ("AtomicLong", "set", "J", "V"),
        ("AtomicLong", "getAndSet", "J", "J"),
        ("AtomicLong", "getAndAdd", "J", "J"),
        ("AtomicLong", "addAndGet", "J", "J"),
        ("AtomicBoolean", "get", "", "Z"),
        ("AtomicBoolean", "set", "Z", "V"),
        ("AtomicBoolean", "getAndSet", "Z", "Z"),
        ("AtomicReference", "get", "", "Ljava/lang/Object;"),
        ("AtomicReference", "set", "Ljava/lang/Object;", "V"),
        ("AtomicReference", "getAndSet", "Ljava/lang/Object;", "Ljava/lang/Object;"),
        ("AtomicIntegerArray", "get", "I", "I"),
        ("AtomicIntegerArray", "set", "II", "V"),
        ("AtomicIntegerArray", "getAndSet", "II", "I"),
        ("AtomicIntegerArray", "compareAndSet", "III", "Z"),
        ("AtomicIntegerArray", "getAndAdd", "II", "I"),
        ("AtomicIntegerArray", "addAndGet", "II", "I"),
        ("AtomicLongArray", "get", "I", "J"),
        ("AtomicLongArray", "set", "IJ", "V"),
        ("AtomicLongArray", "getAndSet", "IJ", "J"),
        ("AtomicLongArray", "compareAndSet", "IJJ", "Z"),
        ("AtomicLongArray", "getAndAdd", "IJ", "J"),
        ("AtomicLongArray", "addAndGet", "IJ", "J"),
        ("AtomicReferenceArray", "get", "I", "Ljava/lang/Object;"),
        ("AtomicReferenceArray", "set", "ILjava/lang/Object;", "V"),
        ("AtomicReferenceArray", "getAndSet", "ILjava/lang/Object;", "Ljava/lang/Object;"),
        ("AtomicReferenceArray", "compareAndSet", "ILjava/lang/Object;Ljava/lang/Object;", "Z"),
    ];
    let mut out: FxHashSet<String> = entries.iter().map(|(c, n, p, r)| format!("{c}.{n}({p}){r}")).collect();
    out.extend(atomics.iter().map(|(c, n, p, r)| format!("{a}{c}.{n}({p}){r}")));
    out
});

/// `BuiltinSpecialProperties.GETTER_FQ_NAMES`: the Java getters of built-in properties.
pub static BUILTIN_SPECIAL_GETTER_FQ_NAMES: LazyLock<FxHashSet<FqName>> = LazyLock::new(|| {
    [
        "java.lang.Enum.name",
        "java.lang.Enum.ordinal",
        "java.util.Collection.size",
        "java.util.Map.size",
        "java.lang.CharSequence.length",
        "java.util.Map.keySet",
        "java.util.Map.values",
        "java.util.Map.entrySet",
        "java.util.concurrent.atomic.AtomicIntegerArray.length",
        "java.util.concurrent.atomic.AtomicLongArray.length",
        "java.util.concurrent.atomic.AtomicReferenceArray.length",
    ]
    .into_iter()
    .map(FqName::parse)
    .collect()
});

/// `BuiltinSpecialProperties.getPropertyNameCandidatesBySpecialGetterName`.
pub fn property_name_candidates_by_special_getter_name(name: Name) -> Vec<Name> {
    static MAP: LazyLock<FxHashMap<&'static str, &'static [&'static str]>> = LazyLock::new(|| {
        [
            ("name", &["name"][..]),
            ("ordinal", &["ordinal"][..]),
            ("size", &["size"][..]),
            ("length", &["length", "size"][..]),
            ("keySet", &["keys"][..]),
            ("values", &["values"][..]),
            ("entrySet", &["entries"][..]),
        ]
        .into_iter()
        .collect()
    });
    MAP.get(name.as_str()).map_or_else(Vec::new, |v| v.iter().map(|n| Name::new(n)).collect())
}

/// `SpecialGenericSignatures.NAME_AND_SIGNATURE_TO_JVM_REPRESENTATION_NAME_MAP` as (built-in
/// signature, built-in name, JVM name), in declaration order.
static RENAMED_BUILT_INS: LazyLock<Vec<(String, &'static str, &'static str)>> = LazyLock::new(|| {
    let a = "java/util/concurrent/atomic/";
    let o = "Ljava/lang/Object;";
    let mut v: Vec<(String, &'static str, &'static str)> = Vec::new();
    let mut add =
        |class: String, name: &'static str, params: &str, ret: &str, jvm: &'static str| v.push((format!("{class}.{name}({params}){ret}"), name, jvm));
    for (n, d, j) in [
        ("toByte", "B", "byteValue"),
        ("toShort", "S", "shortValue"),
        ("toInt", "I", "intValue"),
        ("toLong", "J", "longValue"),
        ("toFloat", "F", "floatValue"),
        ("toDouble", "D", "doubleValue"),
    ] {
        add("java/lang/Number".into(), n, "", d, j);
    }
    add("java/util/List".into(), "removeAt", "I", o, "remove");
    add("java/lang/CharSequence".into(), "get", "I", "C", "charAt");
    for (c, t) in [("AtomicInteger", "I"), ("AtomicLong", "J")] {
        add(format!("{a}{c}"), "load", "", t, "get");
        add(format!("{a}{c}"), "store", t, "V", "set");
        add(format!("{a}{c}"), "exchange", t, t, "getAndSet");
        add(format!("{a}{c}"), "fetchAndAdd", t, t, "getAndAdd");
        add(format!("{a}{c}"), "addAndFetch", t, t, "addAndGet");
    }
    add(format!("{a}AtomicBoolean"), "load", "", "Z", "get");
    add(format!("{a}AtomicBoolean"), "store", "Z", "V", "set");
    add(format!("{a}AtomicBoolean"), "exchange", "Z", "Z", "getAndSet");
    add(format!("{a}AtomicReference"), "load", "", o, "get");
    add(format!("{a}AtomicReference"), "store", o, "V", "set");
    add(format!("{a}AtomicReference"), "exchange", o, o, "getAndSet");
    for (c, t) in [("AtomicIntegerArray", "I"), ("AtomicLongArray", "J")] {
        add(format!("{a}{c}"), "loadAt", "I", t, "get");
        add(format!("{a}{c}"), "storeAt", &format!("I{t}"), "V", "set");
        add(format!("{a}{c}"), "exchangeAt", &format!("I{t}"), t, "getAndSet");
        add(format!("{a}{c}"), "compareAndSetAt", &format!("I{t}{t}"), "Z", "compareAndSet");
        add(format!("{a}{c}"), "fetchAndAddAt", &format!("I{t}"), t, "getAndAdd");
        add(format!("{a}{c}"), "addAndFetchAt", &format!("I{t}"), t, "addAndGet");
    }
    add(format!("{a}AtomicReferenceArray"), "loadAt", "I", o, "get");
    add(format!("{a}AtomicReferenceArray"), "storeAt", &format!("I{o}"), "V", "set");
    add(format!("{a}AtomicReferenceArray"), "exchangeAt", &format!("I{o}"), o, "getAndSet");
    add(
        format!("{a}AtomicReferenceArray"),
        "compareAndSetAt",
        &format!("I{o}{o}"),
        "Z",
        "compareAndSet",
    );
    v
});

/// `SIGNATURE_TO_JVM_REPRESENTATION_NAME[signature]`: the JVM name of a renamed built-in.
pub fn jvm_name_of_renamed_built_in(signature: &str) -> Option<&'static str> {
    RENAMED_BUILT_INS.iter().find(|(s, _, _)| s == signature).map(|(_, _, j)| *j)
}

/// `ORIGINAL_SHORT_NAMES` (`sameAsRenamedInJvmBuiltin`).
pub fn is_same_as_renamed_in_jvm_builtin(name: Name) -> bool {
    RENAMED_BUILT_INS.iter().any(|(_, n, _)| *n == name.as_str())
}

/// `getBuiltinFunctionNamesByJvmName` (`JVM_SHORT_NAME_TO_BUILTIN_SHORT_NAMES_MAP`, last wins).
pub fn builtin_function_name_by_jvm_name(name: Name) -> Option<Name> {
    RENAMED_BUILT_INS
        .iter()
        .rev()
        .find(|(_, _, j)| *j == name.as_str())
        .map(|(_, n, _)| Name::new(n))
}

/// `ERASED_VALUE_PARAMETERS_SIGNATURES` and their short names.
static ERASED_VALUE_PARAMETERS: LazyLock<Vec<(&'static str, String)>> = LazyLock::new(|| {
    let o = "Ljava/lang/Object;";
    let mut v = vec![
        ("contains", format!("java/util/Collection.contains({o})Z")),
        ("remove", format!("java/util/Collection.remove({o})Z")),
        ("containsKey", format!("java/util/Map.containsKey({o})Z")),
        ("containsValue", format!("java/util/Map.containsValue({o})Z")),
        ("remove", format!("java/util/Map.remove({o}{o})Z")),
        ("getOrDefault", format!("java/util/Map.getOrDefault({o}{o}){o}")),
        ("get", format!("java/util/Map.get({o}){o}")),
        ("remove", format!("java/util/Map.remove({o}){o}")),
        ("indexOf", format!("java/util/List.indexOf({o})I")),
        ("lastIndexOf", format!("java/util/List.lastIndexOf({o})I")),
    ];
    for n in ERASED_COLLECTION_PARAMETER_NAMES {
        v.push((n, format!("java/util/Collection.{n}(Ljava/util/Collection;)Z")));
    }
    v
});

/// `ERASED_COLLECTION_PARAMETER_NAMES`.
pub const ERASED_COLLECTION_PARAMETER_NAMES: [&str; 3] = ["containsAll", "removeAll", "retainAll"];

/// `sameAsBuiltinMethodWithErasedValueParameters`.
pub fn is_same_as_builtin_method_with_erased_value_parameters(name: Name) -> bool {
    ERASED_VALUE_PARAMETERS.iter().any(|(n, _)| *n == name.as_str())
}

/// `ERASED_VALUE_PARAMETERS_SIGNATURES`.
pub fn has_erased_value_parameters_in_java(signature: &str) -> bool {
    ERASED_VALUE_PARAMETERS.iter().any(|(_, s)| s == signature)
}

/// `BuiltinSpecialProperties.SPECIAL_SHORT_NAMES`.
pub fn is_builtin_special_property_short_name(name: Name) -> bool {
    matches!(name.as_str(), "name" | "ordinal" | "size" | "length" | "keys" | "values" | "entries")
}

/// `computeJvmDescriptor(includeReturnType = false)` with a custom name and parameter types.
pub fn jvm_descriptor_without_return(env: &dyn TypeEnv, name: &str, parameters: impl IntoIterator<Item = TypeId>) -> String {
    let mut out = format!("{name}(");
    for p in parameters {
        append_cone_type(env, p, &mut out, &mut Vec::new());
    }
    out.push(')');
    out
}
