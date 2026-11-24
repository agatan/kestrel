//! SAM constructors: `buildSamConstructorForRegularClass` / `getSamConstructor` of
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/FirSamResolver.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.

use std::sync::{LazyLock, OnceLock};

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::Modality;
use ktrs_sema::name::{CallableId, Name};
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, Signature, Status, SyntheticKind, TypeParamData, TypeParamOwner, ValueParam};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::types::{Args, Projection, TypeId, TypeParamId};

use crate::java::sam::SamResolver;

use super::ResolutionHost;

static CACHE: LazyLock<Mutex<FxHashMap<ClassSymbol, Option<CallableSymbol>>>> = LazyLock::new(Default::default);

/// `FirSamResolver.getSamConstructor(firClassOrTypeAlias)` (cached per class or type alias).
pub fn sam_constructor(host: &dyn ResolutionHost, class: ClassSymbol) -> Option<CallableSymbol> {
    let build = match class.data().like {
        ClassLikeKind::Class(_) => build_sam_constructor_for_regular_class,
        ClassLikeKind::TypeAlias => build_sam_constructor_for_type_alias,
        ClassLikeKind::AnonymousObject => return None,
    };
    if let Some(r) = CACHE.lock().get(&class) {
        return *r;
    }
    let built = build(host, class);
    *CACHE.lock().entry(class).or_insert(built)
}

/// `buildSamConstructorForTypeAlias(typeAliasSymbol)`: the SAM constructor of the expanded
/// class with the alias's type parameters, the parameter types substituted by the expansion and
/// the expanded type as return type.
fn build_sam_constructor_for_type_alias(host: &dyn ResolutionHost, alias: ClassSymbol) -> Option<CallableSymbol> {
    let s = host.session();
    let ctx = s.ctx;
    let expansion = ctx.fully_expanded_type(s.resolver.alias_expansion(alias)?);
    let class = s.resolver.class_like(s.session, expansion.class_id()?)?;
    if !matches!(class.data().like, ClassLikeKind::Class(_)) {
        return None;
    }
    let for_class = sam_constructor(host, class)?;
    let o = for_class.data();
    // `buildSubstitutorWithUpperBounds(type)`: the constructor owns the type parameters.
    let own: &[TypeParamId] = &o.type_parameters;
    let map: SmallVec<[(TypeParamId, TypeId); 4]> = own
        .iter()
        .zip(expansion.type_arguments())
        .map(|(p, a)| {
            let t = a.type_or_none().unwrap_or_else(|| match p.data().bounds.get().and_then(|b| b.first().copied()) {
                Some(bound) if ctx.contains(bound, &mut |x| matches!(x.kind(), ktrs_sema::types::TypeKind::TypeParameter { param, .. } if own.contains(param))) => {
                    TypeId::error(ktrs_sema::types::ErrorKind::CannotInferTypeParameterType { parameter: *p, reason: format!("Parameter {} has a cycle in its upper bounds", p.name()).into() })
                }
                Some(bound) => bound,
                None => ktrs_sema::typesystem::type_utils::standard_types().nullable_any,
            });
            (*p, t)
        })
        .collect();
    let substitutor = substitutor_by_map(map, false);
    let sig = o.signature.get()?;
    let sub = |t: TypeId| substitutor.substitute_or_self(ctx, t);
    let alias_id = alias.class_id();
    let id = CallableId { package: alias_id.package(), class: alias_id.outer(), name: alias_id.short_name() };
    let mut d = CallableData::new(CallableKind::Function, id, Origin::Synthetic { session: s.session, kind: SyntheticKind::SamConstructor });
    d.dispatch_class = None;
    d.type_parameters = alias.data().type_parameters.clone();
    d.original = Some(for_class);
    if let Some(st) = o.status.get() {
        d.status.set(*st).expect("fresh symbol");
    }
    d.signature
        .set(Signature {
            receiver: None,
            context_parameters: sig.context_parameters.iter().map(|p| ValueParam { ty: sub(p.ty), ..p.clone() }).collect(),
            value_parameters: sig.value_parameters.iter().map(|p| ValueParam { ty: sub(p.ty), vararg_element: p.vararg_element.map(sub), ..p.clone() }).collect(),
        })
        .expect("fresh symbol");
    d.return_type.set(expansion).expect("fresh symbol");
    d.annotations.set(o.annotations.get().cloned().unwrap_or_default()).expect("fresh symbol");
    Some(CallableSymbol::alloc(d))
}

/// `buildSamConstructorForRegularClass(classSymbol)`.
fn build_sam_constructor_for_regular_class(host: &dyn ResolutionHost, class: ClassSymbol) -> Option<CallableSymbol> {
    let sam = SamResolver { ss: host.session().scope_session };
    let info = sam.resolve_function_type_if_sam_interface(class)?;
    let ctx = host.session().ctx;
    let class_id = class.class_id();
    let old_params: &[TypeParamId] = &class.data().type_parameters;
    let new_params: Vec<TypeParamId> = old_params
        .iter()
        .map(|p| {
            TypeParamId::alloc(TypeParamData {
                name: p.name(),
                variance: ktrs_sema::types::Variance::Invariant,
                is_reified: false,
                owner: OnceLock::new(),
                bounds: OnceLock::new(),
                annotations: OnceLock::new(),
            })
        })
        .collect();
    let map: SmallVec<[(TypeParamId, TypeId); 4]> = old_params.iter().zip(&new_params).map(|(o, n)| (*o, TypeId::type_parameter(*n, false))).collect();
    let substitutor = substitutor_by_map(map, false);
    for (n, o) in new_params.iter().zip(old_params) {
        let bounds: Box<[TypeId]> = ctx.get_upper_bounds(*o).iter().map(|b| substitutor.substitute_or_self(ctx, *b)).collect();
        n.data().bounds.set(bounds).expect("fresh type parameter");
        n.data().annotations.set(Box::new([])).expect("fresh type parameter");
    }
    let id = CallableId { package: class_id.package(), class: class_id.outer(), name: class_id.short_name() };
    let session = host.session().session;
    let mut d = CallableData::new(CallableKind::Function, id, Origin::Synthetic { session, kind: SyntheticKind::SamConstructor });
    d.dispatch_class = None;
    d.type_parameters = new_params.clone().into_boxed_slice();
    let class_status = host.session().resolver.class_status(class);
    d.status.set(Status { modality: Modality::Final, ..class_status }).expect("fresh symbol");
    let args: Args = new_params.iter().map(|p| Projection::Invariant(TypeId::type_parameter(*p, false))).collect();
    d.return_type.set(TypeId::class(class_id, args, false)).expect("fresh symbol");
    let function_type = substitutor.substitute_or_self(ctx, info.function_type);
    let parameter = ValueParam {
        name: Name::identifier("function"),
        ty: function_type,
        vararg_element: None,
        has_default: false,
        is_crossinline: false,
        is_noinline: false,
        symbol: None,
    };
    d.signature.set(Signature { receiver: None, context_parameters: SmallVec::new(), value_parameters: smallvec::smallvec![parameter] }).expect("fresh symbol");
    d.annotations.set(info.symbol.data().annotations.get().cloned().unwrap_or_default()).expect("fresh symbol");
    let symbol = CallableSymbol::alloc(d);
    for p in &new_params {
        p.data().owner.set(TypeParamOwner::Callable(symbol)).expect("fresh type parameter");
    }
    Some(symbol)
}
