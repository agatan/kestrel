//! Type alias constructors: the constructor copies of `TypeAliasConstructorsSubstitutingScope`
//! (compiler/fir/semantics.api/.../scopes/impl/TypeAliasConstructorsSubstitutingScope.kt) from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `typealias A<X> = C<X, Int>`: `A(...)` resolves to copies of `C`'s constructors with the
//! alias's type parameters, parameter types substituted by the expansion and the expanded return
//! type. `original` of a copy is the class constructor (`typeAliasConstructorInfo.originalConstructor`).

use std::sync::LazyLock;

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, ClassSymbol, Origin, Signature, SyntheticKind, ValueParam};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::types::{TypeId, TypeParamId};

use super::ResolutionHost;

static CACHE: LazyLock<Mutex<FxHashMap<(ClassSymbol, CallableSymbol), CallableSymbol>>> = LazyLock::new(Default::default);
/// copy → alias.
static ALIAS_OF: LazyLock<Mutex<FxHashMap<CallableSymbol, ClassSymbol>>> = LazyLock::new(Default::default);

/// The type alias of a type alias constructor copy (`typeAliasConstructorInfo.typeAliasSymbol`).
pub fn type_alias_of_constructor(s: CallableSymbol) -> Option<ClassSymbol> {
    ALIAS_OF.lock().get(&s).copied()
}

/// The constructor of `alias` built from the expanded class constructor `constructor`.
pub fn type_alias_constructor(host: &dyn ResolutionHost, alias: ClassSymbol, constructor: CallableSymbol) -> Option<CallableSymbol> {
    if let Some(c) = CACHE.lock().get(&(alias, constructor)) {
        return Some(*c);
    }
    let s = host.session();
    let ctx = s.ctx;
    let expansion = ctx.fully_expanded_type(s.resolver.alias_expansion(alias)?);
    let class = s.resolver.class_like(s.session, expansion.class_id()?)?;
    let class_params: &[TypeParamId] = &class.data().type_parameters;
    let map: SmallVec<[(TypeParamId, TypeId); 4]> =
        class_params.iter().zip(expansion.type_arguments()).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect();
    let substitutor = substitutor_by_map(map, false);
    let o = constructor.data();
    let sig = o.signature.get()?;
    let sub = |t: TypeId| substitutor.substitute_or_self(ctx, t);
    let params: SmallVec<[ValueParam; 2]> = sig
        .value_parameters
        .iter()
        .map(|p| ValueParam { ty: sub(p.ty), vararg_element: p.vararg_element.map(sub), ..p.clone() })
        .collect();
    let mut d = CallableData::new(CallableKind::Constructor, o.id, Origin::Synthetic { session: s.session, kind: SyntheticKind::TypeAliasConstructor });
    d.dispatch_class = o.dispatch_class;
    d.type_parameters = alias.data().type_parameters.clone();
    d.original = Some(constructor);
    if let Some(st) = o.status.get() {
        d.status.set(*st).expect("fresh");
    }
    // `outerType(expandedType)`: a type alias of an inner class (`typealias OI = Outer.Inner`) has
    // the outer type as extension receiver (`Outer().OI()` reads as `fun Outer.OI(): OI`); the
    // explicit receiver of a type alias found at top level is an extension receiver.
    let outer = (s.resolver.is_inner(class))
        .then(|| s.resolver.containing_class(s.session, class))
        .flatten()
        .map(|containing| {
            let own = s.resolver.own_type_parameter_count(class);
            TypeId::class(containing.class_id(), expansion.type_arguments().iter().skip(own).copied().collect::<ktrs_sema::types::Args>(), false)
        });
    d.signature
        .set(Signature { receiver: outer.or(sig.receiver.map(sub)), context_parameters: sig.context_parameters.iter().map(|p| ValueParam { ty: sub(p.ty), ..p.clone() }).collect(), value_parameters: params })
        .expect("fresh");
    d.return_type.set(expansion).expect("fresh");
    d.annotations.set(o.annotations.get().cloned().unwrap_or_default()).expect("fresh");
    let copy = CallableSymbol::alloc(d);
    ALIAS_OF.lock().insert(copy, alias);
    Some(*CACHE.lock().entry((alias, constructor)).or_insert(copy))
}
