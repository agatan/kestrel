//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/typeEnhancement/
//! predefinedEnhancementInfo.kt (and `SignatureBuildingComponents`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use std::sync::LazyLock;

use rustc_hash::FxHashMap;

use ktrs_sema::typesystem::LanguageVersion;

use super::qualifiers::{JavaTypeQualifiers, NullabilityQualifier};
use super::signature_parts::TypeEnhancementInfo;

/// `PredefinedFunctionEnhancementInfo`.
#[derive(Clone, Debug)]
pub struct PredefinedFunctionEnhancementInfo {
    pub return_type_info: Option<TypeEnhancementInfo>,
    pub parameters_info: Vec<Option<TypeEnhancementInfo>>,
    /// `None`: errors for every language version.
    pub errors_since_language_version: Option<LanguageVersion>,
    /// `returnValueStatus == MustUse`.
    pub must_use_return_value: bool,
}

impl PredefinedFunctionEnhancementInfo {
    /// `useWarningsIfErrorModeIsNotEnabledYet` (`warningModeClone` before the version).
    pub fn for_language_version(&self, version: LanguageVersion) -> PredefinedFunctionEnhancementInfo {
        match self.errors_since_language_version {
            Some(since) if version < since => PredefinedFunctionEnhancementInfo {
                return_type_info: self.return_type_info.as_ref().map(|i| i.copy_for_warnings()),
                parameters_info: self.parameters_info.iter().map(|p| p.as_ref().map(|i| i.copy_for_warnings())).collect(),
                errors_since_language_version: None,
                // `warningModeClone` drops the return value status.
                must_use_return_value: false,
            },
            _ => self.clone(),
        }
    }
}

const NULLABLE: JavaTypeQualifiers = JavaTypeQualifiers::new(Some(NullabilityQualifier::Nullable), None, false);
const NOT_PLATFORM: JavaTypeQualifiers = JavaTypeQualifiers::new(Some(NullabilityQualifier::NotNull), None, false);
const NOT_NULLABLE: JavaTypeQualifiers = JavaTypeQualifiers::new(Some(NullabilityQualifier::NotNull), None, true);

const JL_OBJECT: &str = "java/lang/Object";
const JF_PREDICATE: &str = "java/util/function/Predicate";
const JF_FUNCTION: &str = "java/util/function/Function";
const JF_CONSUMER: &str = "java/util/function/Consumer";
const JF_BI_FUNCTION: &str = "java/util/function/BiFunction";
const JF_BI_CONSUMER: &str = "java/util/function/BiConsumer";
const JF_UNARY_OPERATOR: &str = "java/util/function/UnaryOperator";
const JU_STREAM: &str = "java/util/stream/Stream";
const JU_OPTIONAL: &str = "java/util/Optional";
const BOOLEAN: &str = "Z";

type Param = (&'static str, &'static [JavaTypeQualifiers]);

struct F {
    class: &'static str,
    name: &'static str,
    errors_since: Option<(u8, u8)>,
    params: &'static [Param],
    /// `None`: `V` without info.
    returns: Option<Param>,
    must_use: bool,
}

const fn f(class: &'static str, name: &'static str, params: &'static [Param], returns: Option<Param>) -> F {
    F {
        class,
        name,
        errors_since: None,
        params,
        returns,
        must_use: false,
    }
}

const fn must_use(mut x: F) -> F {
    x.must_use = true;
    x
}

const fn since(mut x: F, v: (u8, u8)) -> F {
    x.errors_since = Some(v);
    x
}

/// `escapeClassName`.
fn escape(internal: &str) -> String {
    if internal.len() > 1 {
        format!("L{internal};")
    } else {
        internal.to_string()
    }
}

fn info(qualifiers: &[JavaTypeQualifiers]) -> Option<TypeEnhancementInfo> {
    if qualifiers.is_empty() {
        return None;
    }
    Some(TypeEnhancementInfo {
        map: qualifiers.iter().copied().enumerate().collect(),
    })
}

fn table() -> Vec<F> {
    let list_like = |class: &'static str, version: (u8, u8)| {
        vec![
            since(f(class, "addFirst", &[(JL_OBJECT, &[NOT_PLATFORM])], None), version),
            since(f(class, "addLast", &[(JL_OBJECT, &[NOT_PLATFORM])], None), version),
            since(f(class, "removeFirst", &[], Some((JL_OBJECT, &[NOT_PLATFORM]))), version),
            since(f(class, "removeLast", &[], Some((JL_OBJECT, &[NOT_PLATFORM]))), version),
        ]
    };
    let mut v = vec![
        f(
            "java/util/Iterator",
            "forEachRemaining",
            &[(JF_CONSUMER, &[NOT_PLATFORM, NOT_PLATFORM])],
            None,
        ),
        must_use(f(
            "java/lang/Iterable",
            "spliterator",
            &[],
            Some(("java/util/Spliterator", &[NOT_PLATFORM, NOT_PLATFORM])),
        )),
        f(
            "java/util/Collection",
            "removeIf",
            &[(JF_PREDICATE, &[NOT_PLATFORM, NOT_PLATFORM])],
            Some((BOOLEAN, &[])),
        ),
        must_use(f("java/util/Collection", "stream", &[], Some((JU_STREAM, &[NOT_PLATFORM, NOT_PLATFORM])))),
        must_use(f(
            "java/util/Collection",
            "parallelStream",
            &[],
            Some((JU_STREAM, &[NOT_PLATFORM, NOT_PLATFORM])),
        )),
        f(
            "java/util/List",
            "replaceAll",
            &[(JF_UNARY_OPERATOR, &[NOT_PLATFORM, NOT_PLATFORM])],
            None,
        ),
    ];
    v.extend(list_like("java/util/List", (2, 1)));
    v.extend(list_like("java/util/LinkedList", (2, 1)));
    v.extend(list_like("java/util/LinkedHashSet", (2, 2)));
    v.extend([
        since(
            must_use(f("java/util/LinkedHashSet", "getFirst", &[], Some((JL_OBJECT, &[NOT_PLATFORM])))),
            (2, 2),
        ),
        since(
            must_use(f("java/util/LinkedHashSet", "getLast", &[], Some((JL_OBJECT, &[NOT_PLATFORM])))),
            (2, 2),
        ),
        f(
            "java/util/Map",
            "forEach",
            &[(JF_BI_CONSUMER, &[NOT_PLATFORM, NOT_PLATFORM, NOT_PLATFORM])],
            None,
        ),
        f(
            "java/util/Map",
            "putIfAbsent",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            Some((JL_OBJECT, &[NULLABLE])),
        ),
        f(
            "java/util/Map",
            "replace",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            Some((JL_OBJECT, &[NULLABLE])),
        ),
        f(
            "java/util/Map",
            "replace",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            Some((BOOLEAN, &[])),
        ),
        f(
            "java/util/Map",
            "replaceAll",
            &[(JF_BI_FUNCTION, &[NOT_PLATFORM, NOT_PLATFORM, NOT_PLATFORM, NOT_PLATFORM])],
            None,
        ),
        f(
            "java/util/Map",
            "compute",
            &[
                (JL_OBJECT, &[NOT_PLATFORM]),
                (JF_BI_FUNCTION, &[NOT_PLATFORM, NOT_PLATFORM, NULLABLE, NULLABLE]),
            ],
            Some((JL_OBJECT, &[NULLABLE])),
        ),
        f(
            "java/util/Map",
            "computeIfAbsent",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JF_FUNCTION, &[NOT_PLATFORM, NOT_PLATFORM, NOT_PLATFORM])],
            Some((JL_OBJECT, &[NOT_PLATFORM])),
        ),
        f(
            "java/util/Map",
            "computeIfPresent",
            &[
                (JL_OBJECT, &[NOT_PLATFORM]),
                (JF_BI_FUNCTION, &[NOT_PLATFORM, NOT_PLATFORM, NOT_NULLABLE, NULLABLE]),
            ],
            Some((JL_OBJECT, &[NULLABLE])),
        ),
        f(
            "java/util/Map",
            "merge",
            &[
                (JL_OBJECT, &[NOT_PLATFORM]),
                (JL_OBJECT, &[NOT_NULLABLE]),
                (JF_BI_FUNCTION, &[NOT_PLATFORM, NOT_NULLABLE, NOT_NULLABLE, NULLABLE]),
            ],
            Some((JL_OBJECT, &[NULLABLE])),
        ),
        since(
            f(
                "java/util/LinkedHashMap",
                "putFirst",
                &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
                Some((JL_OBJECT, &[NULLABLE])),
            ),
            (2, 2),
        ),
        since(
            f(
                "java/util/LinkedHashMap",
                "putLast",
                &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
                Some((JL_OBJECT, &[NULLABLE])),
            ),
            (2, 2),
        ),
        must_use(f(JU_OPTIONAL, "empty", &[], Some((JU_OPTIONAL, &[NOT_PLATFORM, NOT_NULLABLE])))),
        must_use(f(
            JU_OPTIONAL,
            "of",
            &[(JL_OBJECT, &[NOT_NULLABLE])],
            Some((JU_OPTIONAL, &[NOT_PLATFORM, NOT_NULLABLE])),
        )),
        must_use(f(
            JU_OPTIONAL,
            "ofNullable",
            &[(JL_OBJECT, &[NULLABLE])],
            Some((JU_OPTIONAL, &[NOT_PLATFORM, NOT_NULLABLE])),
        )),
        must_use(f(JU_OPTIONAL, "get", &[], Some((JL_OBJECT, &[NOT_NULLABLE])))),
        f(JU_OPTIONAL, "ifPresent", &[(JF_CONSUMER, &[NOT_PLATFORM, NOT_NULLABLE])], None),
        f("java/lang/ref/Reference", "get", &[], Some((JL_OBJECT, &[NULLABLE]))),
        f(JF_PREDICATE, "test", &[(JL_OBJECT, &[NOT_PLATFORM])], Some((BOOLEAN, &[]))),
        f(
            "java/util/function/BiPredicate",
            "test",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            Some((BOOLEAN, &[])),
        ),
        f(JF_CONSUMER, "accept", &[(JL_OBJECT, &[NOT_PLATFORM])], None),
        f(
            JF_BI_CONSUMER,
            "accept",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            None,
        ),
        f(JF_FUNCTION, "apply", &[(JL_OBJECT, &[NOT_PLATFORM])], Some((JL_OBJECT, &[NOT_PLATFORM]))),
        f(
            JF_BI_FUNCTION,
            "apply",
            &[(JL_OBJECT, &[NOT_PLATFORM]), (JL_OBJECT, &[NOT_PLATFORM])],
            Some((JL_OBJECT, &[NOT_PLATFORM])),
        ),
        f("java/util/function/Supplier", "get", &[], Some((JL_OBJECT, &[NOT_PLATFORM]))),
    ]);
    v
}

/// `PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE`, keyed by
/// `<internal class name>.<name>(<parameter descriptors>)<return descriptor>`.
pub static PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE: LazyLock<FxHashMap<String, PredefinedFunctionEnhancementInfo>> = LazyLock::new(|| {
    let mut m = FxHashMap::default();
    for e in table() {
        let params: String = e.params.iter().map(|(d, _)| escape(d)).collect();
        let ret = e.returns.map_or("V".to_string(), |(d, _)| escape(d));
        let key = format!("{}.{}({params}){ret}", e.class, e.name);
        m.insert(
            key,
            PredefinedFunctionEnhancementInfo {
                // `returns(type)` without qualifiers (primitive) or no `returns`: no info.
                return_type_info: e.returns.and_then(|(_, q)| info(q)),
                parameters_info: e.params.iter().map(|(_, q)| info(q)).collect(),
                errors_since_language_version: e.errors_since.map(|(major, minor)| LanguageVersion { major, minor }),
                must_use_return_value: e.must_use,
            },
        );
    }
    m
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let m = &*PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE;
        let merge = &m["java/util/Map.merge(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;"];
        assert_eq!(merge.parameters_info[1].as_ref().unwrap().map[&0], NOT_NULLABLE);
        assert!(m.contains_key("java/util/function/Predicate.test(Ljava/lang/Object;)Z"));
        assert!(m["java/util/Collection.stream()Ljava/util/stream/Stream;"].must_use_return_value);
    }
}
