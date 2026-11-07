//! SAM constructors: `buildSamConstructorForRegularClass` / `getSamConstructor` of
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/FirSamResolver.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust. Type alias SAM constructors are not ported.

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

/// `FirSamResolver.getSamConstructor(firClass)` (cached per class).
pub fn sam_constructor(host: &dyn ResolutionHost, class: ClassSymbol) -> Option<CallableSymbol> {
    if !matches!(class.data().like, ClassLikeKind::Class(_)) {
        return None;
    }
    if let Some(r) = CACHE.lock().get(&class) {
        return *r;
    }
    let built = build_sam_constructor_for_regular_class(host, class);
    *CACHE.lock().entry(class).or_insert(built)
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
