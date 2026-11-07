//! Resolved types of nested type refs.
//!
//! FIR replaces every type ref of a declaration header by a `FirResolvedTypeRef` (nested type
//! arguments included, as `FirSpecificTypeResolverTransformer` transforms children first). ktrs
//! keeps header type refs unresolved and stores the resolved type of the outermost ref in the
//! symbol; the types of nested refs are recovered here by matching the type ref structure with
//! the resolved type (`ConeClassLikeType` arguments of `Outer<A>.Inner<B>` are `[B, A]`;
//! function types are `FunctionN<context..., receiver, parameters..., return>`; type alias
//! types keep the written arguments in the abbreviation).

use ktrs_sema::hir::{TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::types::{TypeId, TypeKind};

use super::context::Arena;

/// The nested type refs of `id` (type arguments, function type parts, intersection operands)
/// with their resolved types, in source order.
pub fn nested_types(arena: Arena<'_>, id: TypeRefId, ty: Option<TypeId>) -> Vec<(TypeRefId, Option<TypeId>)> {
    let tr = arena.type_ref(id);
    let mut out = Vec::new();
    match &tr.kind {
        TypeRefKind::User { qualifier, .. } => {
            // Written arguments: the abbreviation of an expanded type alias, else the type.
            let written = ty.map(|t| t.lower_bound_if_flexible()).map(|t| t.attrs().abbreviation.unwrap_or(t));
            let args = written.map(|t| t.type_arguments()).unwrap_or(&[]);
            // Arguments of the last part come first, then those of the outer parts.
            let mut parts_args: Vec<&[TypeProjectionRef]> = qualifier.iter().map(|p| &p.type_arguments[..]).collect();
            parts_args.reverse();
            let mut index = 0;
            let mut per_part: Vec<Vec<(TypeRefId, Option<TypeId>)>> = Vec::new();
            for part in parts_args {
                let mut v = Vec::new();
                for a in part {
                    let resolved = args.get(index).and_then(|p| p.type_or_none());
                    index += 1;
                    match a {
                        TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _) => v.push((*t, resolved)),
                        TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => {}
                    }
                }
                per_part.push(v);
            }
            per_part.reverse();
            out.extend(per_part.into_iter().flatten());
        }
        TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
            let args = ty.map(|t| t.type_arguments()).unwrap_or(&[]);
            let arg = |i: usize| args.get(i).and_then(|p| p.type_or_none());
            let mut i = 0;
            for &c in context_parameters {
                out.push((c, arg(i)));
                i += 1;
            }
            if let Some(r) = receiver {
                out.push((*r, arg(i)));
                i += 1;
            }
            for p in parameters {
                out.push((p.type_ref, arg(i)));
                i += 1;
            }
            let ret = if args.is_empty() { None } else { arg(args.len() - 1) };
            out.push((*return_type, ret));
        }
        TypeRefKind::Intersection { left, right, .. } => {
            let left_ty = ty.and_then(|t| match t.kind() {
                TypeKind::DefinitelyNotNull { original } => Some(*original),
                _ => None,
            });
            out.push((*left, left_ty));
            out.push((*right, None));
        }
        TypeRefKind::Union { types, .. } => out.extend(types.iter().map(|t| (*t, None))),
        TypeRefKind::Generated { args, .. } => {
            let targs = ty.map(|t| t.type_arguments()).unwrap_or(&[]);
            for (i, a) in args.iter().enumerate() {
                out.push((*a, targs.get(i).and_then(|p| p.type_or_none())));
            }
        }
        TypeRefKind::Implicit
        | TypeRefKind::ImplicitBuiltin(_)
        | TypeRefKind::ImplicitNullableAny
        | TypeRefKind::Dynamic { .. }
        | TypeRefKind::TypeParameter(_)
        | TypeRefKind::Resolved(_)
        | TypeRefKind::Error { .. } => {}
    }
    out
}
