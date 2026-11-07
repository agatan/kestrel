//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/
//! FirCorrespondingSupertypesCache.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! A session component: for each class, the map from every class-like supertype constructor
//! to the (captured, unsubstituted) supertypes of the class's default type. Entries are
//! computed without holding the lock (computation may re-enter the type checker) and the
//! first inserted value wins, so the captured types in a cached entry are stable.

use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::name::ClassId;
use crate::types::{CaptureStatus, Projection, TypeId, TypeKind};

use super::checker::SupertypesPolicy;
use super::context::{TypeConstructor, TypeContext};

type SupertypesMap = FxHashMap<ClassId, SmallVec<[TypeId; 1]>>;

/// `FirCorrespondingSupertypesCache`.
#[derive(Default)]
pub struct CorrespondingSupertypesCache {
    cache: RwLock<FxHashMap<ClassId, Option<&'static SupertypesMap>>>,
}

impl CorrespondingSupertypesCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn get_value(&self, ctx: TypeContext<'_>, class: ClassId) -> Option<&'static SupertypesMap> {
        if let Some(v) = self.cache.read().get(&class) {
            return *v;
        }
        let computed = compute_supertypes_map(ctx, class).map(|m| &*Box::leak(Box::new(m)));
        *self.cache.write().entry(class).or_insert(computed)
    }
}

/// `getCorrespondingSupertypes(type, supertypeConstructor)`.
pub fn get_corresponding_supertypes(ctx: TypeContext<'_>, t: TypeId, supertype_constructor: TypeConstructor) -> Option<SmallVec<[TypeId; 2]>> {
    let TypeKind::Class { class, args, .. } = t.kind() else { return None };
    let TypeConstructor::Class(super_class) = supertype_constructor else { return None };

    if *class == super_class {
        return Some(smallvec::smallvec![capture_type(ctx, t)]);
    }

    let map = ctx.env.corresponding_supertypes_cache().get_value(ctx, *class)?;
    let result_types: &[TypeId] = map.get(&super_class).map(|v| &v[..]).unwrap_or(&[]);
    if args.is_empty() {
        return Some(result_types.iter().copied().collect());
    }

    let captured_type = capture_type(ctx, t);
    let substitution_supertype_policy = ctx.substitution_supertype_policy(captured_type);
    Some(result_types.iter().map(|it| substitution_supertype_policy.transform_type(ctx, *it)).collect())
}

fn capture_type(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    ctx.capture_from_arguments(t, CaptureStatus::ForSubtyping).unwrap_or(t)
}

/// `computeSupertypesMap(subtypeLookupTag, state)`.
fn compute_supertypes_map(ctx: TypeContext<'_>, subtype_class: ClassId) -> Option<SupertypesMap> {
    ctx.env.class_info(subtype_class)?;
    let mut resulting_map: SupertypesMap = FxHashMap::default();

    let default_type = TypeId::class(
        subtype_class,
        ctx.env.class_type_parameters(subtype_class).iter().map(|p| Projection::Invariant(TypeId::type_parameter(*p, false))).collect::<crate::types::Args>(),
        false,
    );

    let mut state = ctx.new_type_checker_state(false, true);
    let unresolved = state.any_supertype(
        default_type,
        |it| match it.kind() {
            TypeKind::Class { class, .. } => ctx.env.class_info(*class).is_none(),
            _ => true,
        },
        |supertype| compute_supertype_policy_and_put_in_map(ctx, supertype, &mut resulting_map),
    );
    if unresolved {
        return None;
    }
    // Just optimization: do not preserve mapping from MyClass to MyClass itself
    resulting_map.remove(&subtype_class);
    Some(resulting_map)
}

fn compute_supertype_policy_and_put_in_map(ctx: TypeContext<'_>, supertype: TypeId, resulting_map: &mut SupertypesMap) -> SupertypesPolicy {
    let TypeKind::Class { class, .. } = supertype.kind() else { panic!("class-like supertype expected, got {:?}", supertype) };
    let captured = ctx.capture_from_arguments(supertype, CaptureStatus::ForSubtyping).unwrap_or(supertype);
    resulting_map.entry(*class).or_default().push(captured);
    if ctx.arguments_count(captured) == 0 {
        SupertypesPolicy::LowerIfFlexible
    } else {
        ctx.substitution_supertype_policy(captured)
    }
}
