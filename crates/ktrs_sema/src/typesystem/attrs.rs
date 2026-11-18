//! Port of the `ConeAttributes` combination rules (compiler/fir/cones/src/org/jetbrains/kotlin/
//! fir/types/ConeAttributes.kt, CompilerConeAttributes.kt, AbbreviatedTypeAttribute.kt and
//! compiler/fir/tree .../CustomAnnotationTypeAttribute.kt, ParameterNameTypeAttribute.kt) from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream combines attribute sets key by key with `perform`: for each key, if the left side
//! has the attribute it calls `left.op(right)`, otherwise `right?.op(null)`. Our `Attrs` is a
//! fixed struct, so each key's `union`/`intersect`/`add` is spelled out below.

use crate::types::{attr_flags as f, Attrs, TypeId};

/// Flags whose `union` keeps the attribute only when both sides have it (`union = other`).
const UNION_AND: u16 = f::EXTENSION_FUNCTION_TYPE | f::ENHANCED_NULLABILITY | f::RAW;
/// Flags whose `intersect` keeps the attribute when either side has it (`intersect = this`).
const INTERSECT_OR: u16 = f::EXTENSION_FUNCTION_TYPE | f::ENHANCED_NULLABILITY;
/// Flags whose `intersect` keeps the attribute only when both sides have it (`intersect = other`).
const INTERSECT_AND: u16 = f::RAW;

/// `ConeAttributes.union`.
pub fn union(a: &Attrs, b: &Attrs) -> Attrs {
    if a.is_empty() && b.is_empty() {
        return a.clone();
    }
    Attrs {
        flags: a.flags & b.flags & UNION_AND,
        // AbbreviatedTypeAttribute / CustomAnnotationTypeAttribute: union = null.
        abbreviation: None,
        // ContextFunctionTypeParams: union = other.
        context_function_type_params: if a.context_function_type_params > 0 { b.context_function_type_params } else { 0 },
        annotations: thin_vec::ThinVec::new(),
        // ParameterNameTypeAttribute: union = null.
        parameter_name: None,
        // RefinedTypeForDataFlowTypeAttribute: union = null.
        refined_type_for_data_flow: None,
        // SourceAttribute: union = other ?: this.
        source: b.source.or(a.source),
    }
}

/// `ConeAttributes.intersect`.
pub fn intersect(a: &Attrs, b: &Attrs) -> Attrs {
    if a.is_empty() && b.is_empty() {
        return a.clone();
    }
    Attrs {
        flags: ((a.flags | b.flags) & INTERSECT_OR) | (a.flags & b.flags & INTERSECT_AND),
        abbreviation: None,
        // ContextFunctionTypeParams: intersect = this.
        context_function_type_params: if a.context_function_type_params > 0 {
            a.context_function_type_params
        } else {
            b.context_function_type_params
        },
        annotations: thin_vec::ThinVec::new(),
        // ParameterNameTypeAttribute: intersect = null.
        parameter_name: None,
        // RefinedTypeForDataFlowTypeAttribute: intersect = null.
        refined_type_for_data_flow: None,
        // SourceAttribute: intersect = other ?: this.
        source: b.source.or(a.source),
    }
}

/// `ConeAttributes.add`: every compiler attribute keeps `this` (so presence is OR); the
/// abbreviation prefers `other`; custom annotations are concatenated.
pub fn add(a: &Attrs, b: &Attrs) -> Attrs {
    if b.is_empty() {
        return a.clone();
    }
    if a.is_empty() {
        return b.clone();
    }
    let mut annotations = a.annotations.clone();
    annotations.extend(b.annotations.iter().copied());
    Attrs {
        flags: a.flags | b.flags,
        abbreviation: b.abbreviation.or(a.abbreviation),
        context_function_type_params: if a.context_function_type_params > 0 {
            a.context_function_type_params
        } else {
            b.context_function_type_params
        },
        annotations,
        // ParameterNameTypeAttribute: add = this.
        parameter_name: a.parameter_name.or(b.parameter_name),
        // RefinedTypeForDataFlowTypeAttribute: add = other ?: this.
        refined_type_for_data_flow: b.refined_type_for_data_flow.or(a.refined_type_for_data_flow),
        // SourceAttribute: add = other ?: this.
        source: b.source.or(a.source),
    }
}

/// `attributes.remove(<compiler attribute>)` for flag attributes.
pub fn remove_flags(a: &Attrs, flags: u16) -> Attrs {
    let mut r = a.clone();
    r.flags &= !flags;
    r
}

/// `ConeAttributes.transformTypesWith`: applies `transform` to attributes carrying a type (the
/// abbreviation, the refined type for data flow). Returns `None` if nothing was transformed.
pub fn transform_types_with(a: &Attrs, mut transform: impl FnMut(TypeId) -> Option<TypeId>) -> Option<Attrs> {
    let mut r: Option<Attrs> = None;
    if let Some(abbreviation) = a.abbreviation {
        if let Some(transformed) = transform(abbreviation) {
            let r = r.get_or_insert_with(|| a.clone());
            if transformed != abbreviation {
                // `transformOrNull`: flatten a nested abbreviation to avoid exponential growth.
                r.abbreviation = Some(transformed.attrs().abbreviation.unwrap_or(transformed));
            }
        }
    }
    if let Some(refined) = a.refined_type_for_data_flow {
        if let Some(transformed) = transform(refined) {
            r.get_or_insert_with(|| a.clone()).refined_type_for_data_flow = Some(transformed);
        }
    }
    r
}

/// `ConeAttribute.keepInInferredDeclarationType` filter (`filterNecessaryToKeep`).
pub fn filter_necessary_to_keep(a: &Attrs) -> Attrs {
    let mut r = a.clone();
    r.flags &= !(f::EXACT | f::NO_INFER | f::UNSAFE_VARIANCE);
    r.source = None;
    r
}

/// Whether the attribute set contains a "custom" attribute in the sense of
/// `ConeInferenceContext.isCustomAttribute`: everything that is neither a compiler attribute,
/// `ParameterNameTypeAttribute` nor `CustomAnnotationTypeAttribute`. Our `Attrs` model has
/// only the abbreviation, the implicit-flexible marker and the refined type for data flow in
/// that category.
pub fn split_custom(a: &Attrs) -> (Attrs, Attrs) {
    let custom_flags = f::IMPLICIT_FLEXIBLE;
    let custom = Attrs {
        flags: a.flags & custom_flags,
        abbreviation: a.abbreviation,
        refined_type_for_data_flow: a.refined_type_for_data_flow,
        source: a.source,
        ..Attrs::default()
    };
    let rest = Attrs {
        flags: a.flags & !custom_flags,
        abbreviation: None,
        context_function_type_params: a.context_function_type_params,
        annotations: a.annotations.clone(),
        parameter_name: a.parameter_name,
        refined_type_for_data_flow: None,
        source: None,
    };
    (custom, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(x: u16) -> Attrs {
        Attrs { flags: x, ..Attrs::default() }
    }

    #[test]
    fn combination_rules() {
        let ext = flags(f::EXTENSION_FUNCTION_TYPE);
        let none = Attrs::default();
        assert_eq!(union(&ext, &none).flags, 0);
        assert_eq!(union(&ext, &ext).flags, f::EXTENSION_FUNCTION_TYPE);
        assert_eq!(intersect(&none, &ext).flags, f::EXTENSION_FUNCTION_TYPE);
        let raw = flags(f::RAW);
        assert_eq!(intersect(&raw, &none).flags, 0);
        assert_eq!(intersect(&raw, &raw).flags, f::RAW);
        let exact = flags(f::EXACT);
        assert_eq!(union(&exact, &exact).flags, 0);
        assert_eq!(intersect(&exact, &exact).flags, 0);
        assert_eq!(add(&exact, &ext).flags, f::EXACT | f::EXTENSION_FUNCTION_TYPE);
    }
}
