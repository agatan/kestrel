//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/enhancement/SignatureEnhancement.kt
//! (`FirSignatureEnhancement`, `FirEnhancedSymbolsStorage`), core/compiler.common.jvm/src/org/
//! jetbrains/kotlin/load/java/FakePureImplementationsProvider.kt and `extractDefaultQualifiers` of
//! FirAnnotationTypeQualifierResolver.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! - Class headers (type parameter bounds, supertypes) are enhanced in the class's own session
//!   (`enhanceClassHeaderOnly`), when the header is completed (see `facade`).
//! - Members are enhanced for a use-site session by [`EnhancedSymbolsStorage`], given the members
//!   they override in that session's use-site scope. The input are the unenhanced members'
//!   converted types (`toConeKotlinTypeProbablyFlexible`), which `facade` computes with the same
//!   conversion modes enhancement uses.
//! - Warning-level enhancements: see [`EnhancementWarnings`].
//!
//! Not ported: deferred return types of overrides with implicit types (such overridden members
//! are left out of the return type computation), `inheritedKtPrivateCls`, the must-use status of
//! `@CheckReturnValue`-like annotations (`mustUseReturnValueStatusComponent`) and
//! `setEqualityBoundTypeFromOverridden`.

use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_java::model::{JavaClass, JavaClassifier, JavaType, PrimitiveType};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{
    status_flags as sf, AnnotationValue, CallableData, CallableKind, CallableSymbol, ClassSymbol, ConstValue, Signature, TypeParamData,
    TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::substitution::{substitutor_by_map, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils::{new_flexible, standard_types};
use ktrs_sema::typesystem::TypeContext;

use super::predefined::{PredefinedFunctionEnhancementInfo, PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE};
use super::qualifier_resolver::TypeQualifierResolver;
use super::qualifiers::{AnnotationQualifierApplicabilityType as A, JavaTypeQualifiersByElementType};
use super::signature_parts::{SignatureParts, TypeEnhancementInfo};
use super::type_enhancement::enhance;
use crate::java::annotations::convert_annotations;
use crate::java::facade::{self, convert_bounds, java_class_info, java_member_info, JavaClassInfo, JavaMemberInfo, JavaMemberKind};
use crate::java::session::{JavaAwareEnv, JavaLanguageFeature, JavaSession};
use crate::java::type_conversion::{ConversionMode, JavaTypeConverter};

// ----------------------------------------------------------------------------- default qualifiers

/// `FirAnnotationTypeQualifierResolver.extractDefaultQualifiers(firClass)`: the outer class's (or
/// the package's) defaults merged with the class's annotations. Cached per class.
pub fn class_default_qualifiers(sym: ClassSymbol) -> Option<JavaTypeQualifiersByElementType> {
    let info = java_class_info(sym)?;
    if let Some(qualifiers) = info.default_qualifiers.get() {
        return *qualifiers;
    }
    // Annotation arguments can include raw generic class literals. Their DEFAULT
    // conversion erases bounds (as FIR does), which can re-enter header completion.
    // Never wait for another header's defaults: compute outside the publication slot.
    let qualifiers = {
        let session = info.facade.session();
        let resolver = TypeQualifierResolver::new(session);
        let parent = match info.outer {
            Some(outer) => class_default_qualifiers(outer),
            None => {
                // Module annotations (`module-info`) are not loaded.
                let package = sym.class_id().package();
                let package_info = ClassId::top_level(package, Name::new("package-info"));
                let java_annotations = match info.facade.model_class(package_info) {
                    Some(p) => p.annotations.clone(),
                    None => match info.facade.model().source_package_annotations(package) {
                        Ok(a) => a,
                        Err(e) => {
                            info.facade.report(format!("package-info of {}: {e}", package.as_string()));
                            Vec::new()
                        }
                    }.into(),
                };
                let annotations = convert_annotations(info.facade, &java_annotations, false);
                resolver.extract_and_merge_default_qualifiers(None, &annotations, false)
            }
        };
        let annotations = class_annotations(sym, info);
        resolver.extract_and_merge_default_qualifiers(parent, &annotations, false)
    };
    let _ = info.default_qualifiers.set(qualifiers);
    *info.default_qualifiers.get().expect("Java default qualifiers")
}

fn class_annotations(sym: ClassSymbol, info: &JavaClassInfo) -> Vec<AnnotationValue> {
    match sym.data().annotations.get() {
        Some(a) => a.to_vec(),
        None => convert_annotations(info.facade, &info.java.annotations, info.java.is_deprecated_in_javadoc),
    }
}

// ----------------------------------------------------------------------------- class header

fn parts<'a>(
    env: JavaAwareEnv<'a>,
    resolver: &'a TypeQualifierResolver<'a>,
    container_annotations: &'a [AnnotationValue],
    is_covariant: bool,
    force_only_head: bool,
    applicability: A,
    defaults: Option<JavaTypeQualifiersByElementType>,
    is_vararg: bool,
) -> SignatureParts<'a> {
    SignatureParts {
        env,
        resolver,
        container_annotations,
        is_covariant,
        force_only_head_type_constructor: force_only_head,
        container_applicability_type: applicability,
        container_default_type_qualifiers: defaults,
        container_is_vararg_parameter: is_vararg,
    }
}

/// Enhances one type (`EnhancementSignatureParts.enhance`); returns the type and the type
/// enhanced for warnings when it differs.
#[allow(clippy::too_many_arguments)]
fn enhance_type(
    p: &SignatureParts<'_>,
    t: TypeId,
    overridden: &[(TypeId, Option<TypeId>)],
    predefined: Option<&TypeEnhancementInfo>,
) -> (TypeId, Option<TypeId>) {
    let types: SmallVec<[TypeId; 2]> = overridden.iter().map(|(t, _)| *t).collect();
    let warnings: SmallVec<[Option<TypeId>; 2]> = overridden.iter().map(|(_, w)| *w).collect();
    let qualifiers = p.compute_indexed_qualifiers(t, &types, &warnings, predefined, false);
    let enhanced = enhance(p.env, t, &qualifiers, false).unwrap_or(t);
    (enhanced, super::type_enhancement::enhanced_type_for_warning(p.env, t, &qualifiers))
}

/// `enhanceTypeParameterBounds` for the own type parameters of a class: second round of
/// conversion, then head-only and full enhancement (`enhanceTypeParameterBoundsSecondRound`).
pub fn enhance_class_type_parameter_bounds(sym: ClassSymbol, info: &'static JavaClassInfo) -> Vec<Box<[TypeId]>> {
    let session = info.facade.session();
    let env = JavaAwareEnv::new(session);
    let resolver = TypeQualifierResolver::new(session);
    let context = class_default_qualifiers(sym);
    let converter = JavaTypeConverter::new(info.facade, &info.stack);
    info.java
        .type_parameters
        .iter()
        .zip(info.own_type_parameters.iter())
        .map(|(jp, p)| {
            let second = convert_bounds(&converter, jp, ConversionMode::TypeParameterBoundAfterFirstRound);
            let annotations: &[AnnotationValue] = p.data().annotations.get().map_or(&[], |a| a);
            enhance_bounds(env, &resolver, annotations, context, &second)
        })
        .collect()
}

fn enhance_bounds(
    env: JavaAwareEnv<'_>,
    resolver: &TypeQualifierResolver<'_>,
    annotations: &[AnnotationValue],
    context: Option<JavaTypeQualifiersByElementType>,
    bounds: &[TypeId],
) -> Box<[TypeId]> {
    bounds
        .iter()
        .map(|b| {
            let head = parts(env, resolver, annotations, false, true, A::TypeParameterBounds, context, false);
            let (h, _) = enhance_type(&head, *b, &[], None);
            let full = parts(env, resolver, annotations, false, false, A::TypeParameterBounds, context, false);
            enhance_type(&full, h, &[], None).0
        })
        .collect()
}

/// `FirJavaClass.computeSuperTypeRefsByJavaClass` resolved (`SUPERTYPE` mode), `[Any]` when the
/// class declares none.
pub fn unenhanced_super_types(info: &JavaClassInfo) -> Box<[TypeId]> {
    let converter = JavaTypeConverter::new(info.facade, &info.stack);
    let types: Box<[TypeId]> = info
        .java
        .supertypes
        .iter()
        .map(|t| converter.to_resolved_type(&JavaType::Classifier(t.clone()), ConversionMode::Supertype))
        .collect();
    if types.is_empty() {
        Box::new([standard_types().any])
    } else {
        types
    }
}

/// `FirSignatureEnhancement.enhanceSuperTypes` (with `@PurelyImplements` and the fake pure
/// implementations).
pub fn enhance_class_super_types(sym: ClassSymbol, info: &'static JavaClassInfo) -> Box<[TypeId]> {
    let session = info.facade.session();
    let env = JavaAwareEnv::new(session);
    let resolver = TypeQualifierResolver::new(session);
    let context = class_default_qualifiers(sym);
    let non_enhanced = unenhanced_super_types(info);
    let (pure, pure_for_warning) = purely_implemented_supertypes(sym, info, session);
    let excluded: SmallVec<[ClassId; 2]> = pure.iter().chain(pure_for_warning.iter()).filter_map(|t| t.class_id()).collect();
    let p = parts(env, &resolver, &[], false, false, A::TypeUse, context, false);
    let mut result: Vec<TypeId> = non_enhanced
        .iter()
        .map(|t| enhance_type(&p, *t, &[], None).0)
        .filter(|t| !t.class_id().is_some_and(|c| excluded.contains(&c)))
        .collect();
    result.extend(pure);
    result.extend(pure_for_warning);
    result.into_boxed_slice()
}

/// `FakePureImplementationsProvider.getPurelyImplementedInterface`.
fn fake_pure_implementation(class: ClassId) -> Option<ClassId> {
    let s = class.as_fq_name().as_string();
    let target = match s.as_str() {
        "java.util.ArrayList" | "java.util.LinkedList" => "kotlin/collections/MutableList",
        "java.util.HashSet" | "java.util.TreeSet" | "java.util.LinkedHashSet" => "kotlin/collections/MutableSet",
        "java.util.HashMap"
        | "java.util.TreeMap"
        | "java.util.LinkedHashMap"
        | "java.util.concurrent.ConcurrentHashMap"
        | "java.util.concurrent.ConcurrentSkipListMap" => "kotlin/collections/MutableMap",
        "java.util.function.UnaryOperator" => "java/util/function/Function",
        "java.util.function.BinaryOperator" => "java/util/function/BiFunction",
        _ => return None,
    };
    Some(ClassId::from_string(target))
}

/// `FakePureImplementationsProviderWithUpdates` (`ConcurrentMapPurelyImplemented`).
fn pure_implementation_with_updates(class: ClassId) -> Option<ClassId> {
    match class.as_fq_name().as_string().as_str() {
        "java.util.concurrent.ConcurrentHashMap" | "java.util.concurrent.ConcurrentSkipListMap" => {
            Some(ktrs_sema::class_id!("java/util/concurrent/ConcurrentMap"))
        }
        _ => None,
    }
}

/// `isValidJavaFqName`.
fn is_valid_java_fq_name(s: &str) -> bool {
    s.split('.').all(|part| {
        let mut chars = part.chars();
        matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_' || c == '$') && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    })
}

/// `getPurelyImplementedSupertypesWithEnhancement`: the types, and the type for warnings.
fn purely_implemented_supertypes(sym: ClassSymbol, info: &JavaClassInfo, session: &dyn JavaSession) -> (Vec<TypeId>, Option<TypeId>) {
    let purely_implements = FqName::parse("kotlin.jvm.PurelyImplements");
    let from_annotation = class_annotations(sym, info)
        .iter()
        .find(|a| a.class_id.as_fq_name() == purely_implements)
        .and_then(|a| match a.arguments.first() {
            Some((_, ConstValue::String(s))) if !s.trim().is_empty() && is_valid_java_fq_name(s) => {
                let fq = FqName::parse(s);
                Some(ClassId::top_level(fq.parent().unwrap_or(FqName::ROOT), fq.short_name()))
            }
            _ => None,
        });
    let class_id = sym.class_id();
    let settings = session.settings();
    let concurrent_map = settings.supports(JavaLanguageFeature::ConcurrentMapPurelyImplemented);
    let ids: Vec<ClassId> = [
        from_annotation,
        if concurrent_map {
            pure_implementation_with_updates(class_id)
        } else {
            None
        },
        fake_pure_implementation(class_id),
    ]
    .into_iter()
    .flatten()
    .collect();
    let for_warnings = if concurrent_map {
        None
    } else {
        pure_implementation_with_updates(class_id)
    };
    let types = ids
        .into_iter()
        .filter_map(|id| build_purely_implemented_supertype(sym, session, id, from_annotation, false))
        .collect();
    let warning = for_warnings.and_then(|id| build_purely_implemented_supertype(sym, session, id, from_annotation, true));
    (types, warning)
}

/// `buildPurelyImplementedSupertypeWithEnhancement`. For warnings, the arguments are flexible
/// (the `ExplicitTypeArgumentIfMadeFlexibleSynthetically` attribute is not represented).
fn build_purely_implemented_supertype(
    sym: ClassSymbol,
    session: &dyn JavaSession,
    id: ClassId,
    from_annotation: Option<ClassId>,
    for_warnings: bool,
) -> Option<TypeId> {
    let super_symbol = session.class_symbol(id)?;
    let super_count = super_symbol.data().type_parameters.len();
    let params = &sym.data().type_parameters;
    let args: Vec<TypeId> = if params.len() == super_count {
        params.iter().map(|p| TypeId::type_parameter(*p, false)).collect()
    } else if params.len() == 1 && super_count > 1 && from_annotation.is_none() {
        vec![TypeId::type_parameter(params[0], false); super_count]
    } else {
        return None;
    };
    let args: Args = args
        .into_iter()
        .map(|t| {
            if for_warnings {
                let TypeKind::TypeParameter { param, .. } = t.kind() else {
                    unreachable!()
                };
                Projection::Invariant(new_flexible(t, TypeId::type_parameter(*param, true)))
            } else {
                Projection::Invariant(t)
            }
        })
        .collect();
    Some(TypeId::class(id, args, false))
}

// ----------------------------------------------------------------------------- members

/// Types of an enhanced member enhanced for warnings (`EnhancedTypeForWarningAttribute` of the
/// corresponding types upstream); `None` where nothing is enhanced for warnings. Checkers report
/// `NULLABILITY_MISMATCH_BASED_ON_JAVA_ANNOTATIONS` / `TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS`
/// from them.
#[derive(Clone, Debug, Default)]
pub struct EnhancementWarnings {
    pub return_type: Option<TypeId>,
    pub receiver: Option<TypeId>,
    pub value_parameters: Vec<Option<TypeId>>,
}

/// Enhanced member -> what it was enhanced from.
pub struct EnhancedMemberInfo {
    pub unenhanced: CallableSymbol,
    pub warnings: Option<EnhancementWarnings>,
}

/// Sharded: checkers and scopes read it for most referenced callables from every thread.
static ENHANCED: LazyLock<crate::library::cache::SideTable<CallableSymbol, EnhancedMemberInfo>> = LazyLock::new(crate::library::cache::SideTable::new);

/// The enhancement data of an enhanced Java member.
pub fn enhanced_member_info(s: CallableSymbol) -> Option<&'static EnhancedMemberInfo> {
    ENHANCED.get(&s)
}

/// `FirEnhancedSymbolsStorage` of a use-site session.
pub struct EnhancedSymbolsStorage {
    pub session: &'static dyn JavaSession,
    cache: RwLock<FxHashMap<CallableSymbol, CallableSymbol>>,
}

impl EnhancedSymbolsStorage {
    pub fn new(session: &'static dyn JavaSession) -> EnhancedSymbolsStorage {
        EnhancedSymbolsStorage {
            session,
            cache: RwLock::new(FxHashMap::default()),
        }
    }

    /// `enhancedFunction` / `enhancedConstructor` / `enhancedProperty`: the enhanced version of
    /// a declared Java member, given the members it overrides; other symbols are returned as
    /// they are. Cached per member (a racing duplicate is dropped).
    pub fn enhanced(&self, member: CallableSymbol, overridden: &[CallableSymbol]) -> CallableSymbol {
        if let Some(e) = self.cache.read().get(&member) {
            return *e;
        }
        let Some(info) = java_member_info(member) else { return member };
        let enhanced = match enhance_member(self.session, member, info, overridden, false) {
            Some((s, warnings)) => {
                ENHANCED.insert(s, EnhancedMemberInfo { unenhanced: member, warnings });
                s
            }
            None => member,
        };
        *self.cache.write().entry(member).or_insert(enhanced)
    }
}

/// `enhancedFunction` of an intersection override whose dispatch receiver is the Java class and
/// whose key is an enhanced Java member (`isEnhanceableIntersection`): a Java class inheriting a
/// Java member and the Kotlin member it overrides (`LinkedHashMap.put` from `HashMap` and from its
/// purely implemented `MutableMap`) gets the Kotlin types. Not registered as an enhanced Java
/// member: the copy stays an intersection override.
pub fn enhanced_intersection_override(storage: &EnhancedSymbolsStorage, member: CallableSymbol, overridden: &[CallableSymbol]) -> CallableSymbol {
    if let Some(e) = storage.cache.read().get(&member) {
        return *e;
    }
    let key = crate::member_scopes::unwrap_fake_overrides(member);
    let Some(java) = enhanced_member_info(key).and_then(|i| java_member_info(i.unenhanced)) else { return member };
    let enhanced = enhance_member(storage.session, member, java, overridden, true).map_or(member, |(s, _)| s);
    *storage.cache.write().entry(member).or_insert(enhanced)
}

/// The warnings of the enhanced Java member an overridden member was copied from.
fn overridden_warnings(member: CallableSymbol) -> Option<&'static EnhancementWarnings> {
    enhanced_member_info(crate::member_scopes::unwrap_fake_overrides(member))?
        .warnings
        .as_ref()
}

/// The type enhanced for warnings of the `index`-th parameter position of an overridden member.
fn overridden_parameter_warning(member: CallableSymbol, index: usize) -> Option<TypeId> {
    let w = overridden_warnings(member)?;
    let sig = member.data().signature.get()?;
    let contexts = sig.context_parameters.len();
    if index < contexts {
        return None;
    }
    if sig.receiver.is_some() && index == contexts {
        return w.receiver;
    }
    let shift = contexts + usize::from(sig.receiver.is_some());
    w.value_parameters.get(index.checked_sub(shift)?).copied().flatten()
}

/// `TypeInSignature.ValueParameter(index).getTypeRef(member)` for an overridden member.
fn overridden_parameter_type(member: CallableSymbol, index: usize) -> Option<TypeId> {
    let d = member.data();
    let sig = d.signature.get()?;
    let contexts = sig.context_parameters.len();
    if index < contexts {
        return Some(sig.context_parameters[index].ty);
    }
    if let Some(r) = sig.receiver {
        if index == contexts {
            return Some(r);
        }
    }
    if matches!(d.kind, CallableKind::Property | CallableKind::SyntheticProperty) {
        return d.return_type.get().copied();
    }
    let shift = contexts + usize::from(sig.receiver.is_some());
    sig.value_parameters.get(index.checked_sub(shift)?).map(|p| p.ty)
}

/// The JVM descriptor of a Java type's erasure (`computeJvmDescriptor` for Java methods).
fn descriptor(class: &JavaClass, t: &JavaType, method_type_parameters: &[ktrs_java::model::JavaTypeParameter]) -> String {
    descriptor_rec(class, t, method_type_parameters, &mut Vec::new())
}

fn descriptor_rec(
    class: &JavaClass,
    t: &JavaType,
    method_type_parameters: &[ktrs_java::model::JavaTypeParameter],
    visited: &mut Vec<Name>,
) -> String {
    match t {
        JavaType::Primitive(p) => match p.ty {
            None => "V".into(),
            Some(PrimitiveType::Boolean) => "Z".into(),
            Some(PrimitiveType::Char) => "C".into(),
            Some(PrimitiveType::Byte) => "B".into(),
            Some(PrimitiveType::Short) => "S".into(),
            Some(PrimitiveType::Int) => "I".into(),
            Some(PrimitiveType::Float) => "F".into(),
            Some(PrimitiveType::Long) => "J".into(),
            Some(PrimitiveType::Double) => "D".into(),
        },
        JavaType::Array(a) => format!("[{}", descriptor_rec(class, &a.component_type, method_type_parameters, visited)),
        JavaType::Wildcard(_) => "Ljava/lang/Object;".into(),
        JavaType::Classifier(c) => match c.classifier {
            JavaClassifier::Class(id) => format!("L{};", internal_name(id)),
            JavaClassifier::Unresolved(fq) => format!("L{};", fq.as_string().replace('.', "/")),
            JavaClassifier::TypeParameter(r) => {
                // Cyclic bounds (`A extends B, B extends A`) erase to `Object`.
                if visited.contains(&r.name) {
                    return "Ljava/lang/Object;".into();
                }
                visited.push(r.name);
                let bound = method_type_parameters
                    .iter()
                    .chain(class.type_parameters.iter())
                    .find(|p| p.name == r.name)
                    .and_then(|p| p.upper_bounds.first());
                match bound {
                    Some(b) => descriptor_rec(class, &JavaType::Classifier(b.clone()), method_type_parameters, visited),
                    None => "Ljava/lang/Object;".into(),
                }
            }
        },
    }
}

fn internal_name(id: ClassId) -> String {
    let package = id.package().as_string().replace('.', "/");
    let relative = id.relative().as_string().replace('.', "$");
    if package.is_empty() {
        relative
    } else {
        format!("{package}/{relative}")
    }
}

/// `PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE[signature]` of a Java method.
fn predefined_info(
    class: ClassId,
    java: &JavaClass,
    method: &ktrs_java::model::JavaMethod,
    session: &dyn JavaSession,
) -> Option<PredefinedFunctionEnhancementInfo> {
    let params: String = method
        .value_parameters
        .iter()
        .map(|p| descriptor(java, &p.ty, &method.type_parameters))
        .collect();
    let ret = descriptor(java, &method.return_type, &method.type_parameters);
    let key = format!("{}.{}({params}){ret}", internal_name(class), method.name.as_str());
    let info = PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE.get(&key)?;
    let info = info.for_language_version(session.settings().language_version);
    if info.parameters_info.len() != method.value_parameters.len() {
        panic!("predefined enhancement info for {key} has {} parameters", info.parameters_info.len());
    }
    Some(info)
}

/// Annotations of the `index`-th value parameter of a Java member.
fn parameter_annotations(class_info: &JavaClassInfo, kind: JavaMemberKind, index: usize) -> Vec<AnnotationValue> {
    let java = &*class_info.java;
    let params = match kind {
        JavaMemberKind::Method(i) => &java.methods[i].value_parameters,
        JavaMemberKind::Constructor(i) => &java.constructors[i].value_parameters,
        JavaMemberKind::RecordConstructor => {
            return convert_annotations(class_info.facade, &java.record_components[index].annotations, false);
        }
        _ => return Vec::new(),
    };
    params
        .get(index)
        .map_or_else(Vec::new, |p| convert_annotations(class_info.facade, &p.annotations, false))
}

/// `enhance(original, name, precomputedOverridden)` for functions and constructors,
/// `enhance(original, name)` for fields. `None` when the member is not enhanceable.
/// `enhanceMethod` of a declared Java member, or of an intersection override in its Java class
/// (`isEnhanceableIntersection`; `info` is then the Java declaration it was copied from, whose
/// parameter annotations its parameters carry).
fn enhance_member(
    session: &'static dyn JavaSession,
    member: CallableSymbol,
    info: &JavaMemberInfo,
    overridden: &[CallableSymbol],
    intersection: bool,
) -> Option<(CallableSymbol, Option<EnhancementWarnings>)> {
    let class_info = java_class_info(info.class)?;
    let d = member.data();
    match info.kind {
        // Not Java declarations upstream (`enumEntries` has a Kotlin origin; enum entries keep
        // their resolved type).
        JavaMemberKind::EnumEntries => return None,
        JavaMemberKind::Field(i) if class_info.java.fields[i].is_enum_entry => return None,
        _ => {}
    }
    let env = JavaAwareEnv::new(session);
    let ctx = TypeContext::new(&env);
    let resolver = TypeQualifierResolver::new(session);
    let context = class_default_qualifiers(info.class);
    let annotations: &[AnnotationValue] = d.annotations.get().map_or(&[], |a| a);
    // `computeDefaultQualifiers`: none for fake overrides.
    let default_qualifiers = if intersection { None } else { resolver.extract_and_merge_default_qualifiers(context, annotations, false) };
    let is_annotation_class = class_info.java.is_annotation_type;
    let return_type = *d.return_type.get().expect("Java member return type");

    if let JavaMemberKind::Field(i) = info.kind {
        let field = &class_info.java.fields[i];
        let p = parts(env, &resolver, annotations, true, false, A::Field, default_qualifiers, false);
        let (mut t, warning) = enhance_type(&p, return_type, &[], None);
        if field.modifiers.is_static
            && field.has_constant_not_null_initializer
            && t.lower_bound_if_flexible().class_id() == Some(standard_class_ids().string)
        {
            t = ctx.with_nullability(t, false);
        }
        let mut data = CallableData::new(d.kind, d.id, d.origin);
        data.dispatch_class = d.dispatch_class;
        let s = CallableSymbol::alloc(data);
        let nd = s.data();
        nd.status.set(*d.status.get().expect("status")).expect("fresh");
        nd.signature.set(Signature::default()).expect("fresh");
        nd.return_type.set(t).expect("fresh");
        nd.annotations.set(annotations.into()).expect("fresh");
        nd.constant.set(d.constant.get().cloned().flatten()).expect("fresh");
        let warnings = warning.map(|w| EnhancementWarnings {
            return_type: Some(w),
            ..Default::default()
        });
        return Some((s, warnings));
    }

    // `enhanceTypeParameterBounds(firMethod)`: own type parameters of the member.
    let own_params: Vec<TypeParamId> = d
        .type_parameters
        .iter()
        .copied()
        .filter(|p| matches!(p.data().owner.get(), Some(TypeParamOwner::Callable(c)) if *c == member))
        .collect();
    // The copied type parameters of a generic intersection override have no Java bounds to
    // enhance from here; such members keep their flexible signature.
    if intersection && !own_params.is_empty() {
        return None;
    }
    let own_java_params: &[ktrs_java::model::JavaTypeParameter] = match info.kind {
        JavaMemberKind::Method(i) => &class_info.java.methods[i].type_parameters,
        JavaMemberKind::Constructor(i) => &class_info.java.constructors[i].type_parameters,
        _ => &[],
    };
    let enhanced_bounds: Vec<Box<[TypeId]>> = {
        let converter = JavaTypeConverter::new(class_info.facade, info.stack);
        own_java_params
            .iter()
            .zip(&own_params)
            .map(|(jp, p)| {
                let second = convert_bounds(&converter, jp, ConversionMode::TypeParameterBoundAfterFirstRound);
                let a: &[AnnotationValue] = p.data().annotations.get().map_or(&[], |a| a);
                enhance_bounds(env, &resolver, a, context, &second)
            })
            .collect()
    };

    // The JVM descriptor of an intersection override (with the substituted types) is not
    // computed; none of the predefined signatures is inherited without being declared.
    let predefined = match info.kind {
        _ if intersection => None,
        JavaMemberKind::Method(i) => predefined_info(info.class.class_id(), &class_info.java, &class_info.java.methods[i], session),
        _ => None,
    };

    let is_function = d.kind == CallableKind::Function;
    // Return type.
    let (new_return, return_warning) = if is_function {
        let overridden_returns: Vec<(TypeId, Option<TypeId>)> = overridden
            .iter()
            .filter_map(|o| Some((o.data().return_type.get().copied()?, overridden_warnings(*o).and_then(|w| w.return_type))))
            .collect();
        let applicability = A::MethodReturnType;
        let p = parts(env, &resolver, annotations, true, false, applicability, default_qualifiers, false);
        enhance_type(
            &p,
            return_type,
            &overridden_returns,
            predefined.as_ref().and_then(|i| i.return_type_info.as_ref()),
        )
    } else {
        (return_type, None)
    };

    // The shape (context parameters, receiver) of the representative overridden member.
    let representative = overridden.iter().min_by(|a, b| {
        let key = |s: &CallableSymbol| {
            let sig = s.data().signature.get();
            (
                std::cmp::Reverse(sig.map_or(0, |g| g.context_parameters.len())),
                std::cmp::Reverse(sig.is_some_and(|g| g.receiver.is_some())),
            )
        };
        key(a).cmp(&key(b))
    });
    let context_count = representative
        .and_then(|r| r.data().signature.get())
        .map_or(0, |s| s.context_parameters.len());
    let has_receiver = representative
        .and_then(|r| r.data().signature.get())
        .is_some_and(|s| s.receiver.is_some());

    let sig = d.signature.get().expect("Java member signature");
    let mut enhanced_params: Vec<(TypeId, Option<TypeId>)> = Vec::with_capacity(sig.value_parameters.len());
    for (index, vp) in sig.value_parameters.iter().enumerate() {
        let param_annotations = parameter_annotations(class_info, info.kind, index);
        let defaults = resolver.extract_and_merge_default_qualifiers(default_qualifiers, &param_annotations, false);
        let overridden_types: Vec<(TypeId, Option<TypeId>)> = overridden
            .iter()
            .filter_map(|o| Some((overridden_parameter_type(*o, index)?, overridden_parameter_warning(*o, index))))
            .collect();
        let p = parts(
            env,
            &resolver,
            &param_annotations,
            false,
            false,
            A::ValueParameter,
            defaults,
            vp.vararg_element.is_some(),
        );
        let predefined_param = predefined.as_ref().and_then(|i| i.parameters_info.get(index)).and_then(|p| p.as_ref());
        let _ = is_annotation_class;
        enhanced_params.push(enhance_type(&p, vp.ty, &overridden_types, predefined_param));
    }

    // `copyTypeParametersWithNewContainingDeclaration`.
    let new_params: Vec<TypeParamId> = own_params
        .iter()
        .map(|p| {
            let o = p.data();
            TypeParamId::alloc(TypeParamData {
                name: o.name,
                variance: o.variance,
                is_reified: o.is_reified,
                owner: std::sync::OnceLock::new(),
                bounds: std::sync::OnceLock::new(),
                annotations: std::sync::OnceLock::new(),
            })
        })
        .collect();
    let substitutor: Option<Box<dyn ConeSubstitutor>> = if new_params.is_empty() {
        None
    } else {
        let map: SmallVec<[(TypeParamId, TypeId); 4]> = own_params
            .iter()
            .zip(&new_params)
            .map(|(o, n)| (*o, TypeId::type_parameter(*n, false)))
            .collect();
        Some(substitutor_by_map(map, false))
    };
    let subst = |t: TypeId| match &substitutor {
        Some(s) => s.substitute_or_self(ctx, t),
        None => t,
    };
    for ((n, o), bounds) in new_params.iter().zip(&own_params).zip(&enhanced_bounds) {
        n.data()
            .bounds
            .set(bounds.iter().map(|b| subst(*b)).collect())
            .expect("fresh type parameter");
        n.data()
            .annotations
            .set(o.data().annotations.get().cloned().unwrap_or_default())
            .expect("fresh type parameter");
    }

    let mut context_parameters: SmallVec<[ValueParam; 0]> = SmallVec::new();
    let mut receiver = None;
    let mut value_parameters: SmallVec<[ValueParam; 2]> = SmallVec::new();
    let mut warnings = EnhancementWarnings {
        return_type: return_warning.map(&subst),
        ..Default::default()
    };
    let mut any_warning = return_warning.is_some();
    for (index, (vp, (t, w))) in sig.value_parameters.iter().zip(&enhanced_params).enumerate() {
        let t = subst(*t);
        any_warning |= w.is_some();
        let w = w.map(&subst);
        let mut p = vp.clone();
        p.ty = t;
        if p.vararg_element.is_some() {
            p.vararg_element = facade::array_element_type(t);
        }
        if index < context_count {
            context_parameters.push(p);
        } else if has_receiver && index == context_count {
            receiver = Some(t);
            warnings.receiver = w;
        } else {
            value_parameters.push(p);
            warnings.value_parameters.push(w);
        }
    }

    let mut status = *d.status.get().expect("Java member status");
    if status.flags & (sf::RETURN_VALUE_MUST_USE | sf::RETURN_VALUE_IGNORABLE) == 0 {
        if predefined.as_ref().is_some_and(|p| p.must_use_return_value) {
            status.flags |= sf::RETURN_VALUE_MUST_USE;
        } else if let Some(o) = overridden.iter().find_map(|o| {
            o.data()
                .status
                .get()
                .map(|s| s.flags & (sf::RETURN_VALUE_MUST_USE | sf::RETURN_VALUE_IGNORABLE))
                .filter(|f| *f != 0)
        }) {
            status.flags |= o;
        }
    }

    let mut data = CallableData::new(d.kind, d.id, d.origin);
    data.dispatch_class = d.dispatch_class;
    data.dispatch_receiver_type = d.dispatch_receiver_type;
    if intersection {
        // `FirIntersectionOverrideFunctionSymbol(methodId, overriddenMembers)`.
        data.original = d.original;
        data.intersections = overridden.iter().copied().collect();
    }
    let mut tps: Vec<TypeParamId> = d.type_parameters.iter().copied().filter(|p| !own_params.contains(p)).collect();
    tps.extend(new_params.iter().copied());
    data.type_parameters = tps.into_boxed_slice();
    let s = CallableSymbol::alloc(data);
    for p in &new_params {
        p.data().owner.set(TypeParamOwner::Callable(s)).expect("fresh type parameter");
    }
    let nd = s.data();
    nd.signature
        .set(Signature {
            receiver,
            context_parameters,
            value_parameters,
        })
        .expect("fresh");
    nd.return_type.set(subst(new_return)).expect("fresh");
    // `updateIsOperatorFlagIfNeeded`.
    if is_function {
        let dispatch_receiver = if status.has(sf::STATIC) {
            None
        } else {
            Some(nd.dispatch_receiver_type.unwrap_or_else(|| facade::default_type(info.class)))
        };
        if crate::operator_checks::is_operator(ctx, s, dispatch_receiver) {
            status.flags |= sf::OPERATOR;
        }
    }
    nd.status.set(status).expect("fresh");
    nd.annotations.set(annotations.into()).expect("fresh");
    nd.constant.set(None).expect("fresh");
    Some((s, any_warning.then_some(warnings)))
}
