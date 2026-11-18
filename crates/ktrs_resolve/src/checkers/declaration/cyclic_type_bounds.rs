//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirCyclicTypeBoundsChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust. The declared bounds of a type parameter with cyclic bounds (`ConeCyclicTypeBound`) are
//! those the TYPES phase recorded (`cyclic_type_parameter_bounds`).

use ktrs_sema::hir::{DeclId, DeclKind};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::symbol_renderer as sr;

/// `FirCyclicTypeBoundsChecker`.
pub fn cyclic_type_bounds_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (type_parameters, is_class) = match &d.decl.kind {
        DeclKind::Class(c) => (&c.type_parameters[..], true),
        DeclKind::Function(f) => (&f.type_parameters[..], false),
        DeclKind::Property(p) => (&p.type_parameters[..], false),
        _ => return,
    };
    if type_parameters.is_empty() {
        return;
    }
    let symbol_of = |arena: Arena<'_>, p: DeclId| match ctx.symbol_of(arena, p) {
        Some(Sym::TypeParameter(t)) => Some(t),
        _ => None,
    };
    let recorded = ctx.r.session(ctx.session).cyclic_type_parameter_bounds[ctx.file_idx as usize].get();
    // `originalBounds()`.
    let original_bounds = |p: TypeParamId| -> Vec<TypeId> {
        match recorded.and_then(|m| m.get(&p)) {
            Some(bounds) => bounds.to_vec(),
            None => p.data().bounds.get().map(|b| b.to_vec()).unwrap_or_default(),
        }
    };
    let mut processed: Vec<TypeParamId> = Vec::new();
    let mut cycles: Vec<Vec<TypeParamId>> = Vec::new();
    let mut path: Vec<TypeParamId> = Vec::new();
    fn find_cycles(p: TypeParamId, original_bounds: &dyn Fn(TypeParamId) -> Vec<TypeId>, processed: &mut Vec<TypeParamId>, path: &mut Vec<TypeParamId>, cycles: &mut Vec<Vec<TypeParamId>>) {
        if !processed.contains(&p) {
            processed.push(p);
            path.push(p);
            let mut next: Vec<TypeParamId> = Vec::new();
            for b in original_bounds(p) {
                if let Some(n) = type_parameter_of(b) {
                    if !next.contains(&n) {
                        next.push(n);
                    }
                }
            }
            for n in next {
                find_cycles(n, original_bounds, processed, path, cycles);
            }
            path.pop();
        } else if !path.is_empty() {
            let start = path.iter().position(|x| *x == p).unwrap_or(path.len());
            cycles.push(path[start..].to_vec());
        }
    }
    for &p in type_parameters {
        if let Some(t) = symbol_of(d.arena, p) {
            find_cycles(t, &original_bounds, &mut processed, &mut path, &mut cycles);
        }
    }
    // The declaration of a type parameter: of this declaration or of a containing one.
    let declaration_of = |t: TypeParamId| -> Option<(Arena<'_>, DeclId)> {
        if let Some(p) = type_parameters.iter().copied().find(|p| symbol_of(d.arena, *p) == Some(t)) {
            return Some((d.arena, p));
        }
        ctx.containing_declarations.iter().rev().find_map(|c| {
            let params: &[DeclId] = match &c.decl.kind {
                DeclKind::Class(k) | DeclKind::AnonymousObject(k) => &k.type_parameters,
                DeclKind::Function(f) => &f.type_parameters,
                DeclKind::Property(p) => &p.type_parameters,
                _ => &[],
            };
            params.iter().copied().find(|p| symbol_of(c.arena, *p) == Some(t)).map(|p| (c.arena, p))
        })
    };
    for cycle in &cycles {
        let rendered = cycle.iter().map(|t| sr::symbol(ctx.r, ctx.session, Sym::TypeParameter(*t))).collect::<Vec<_>>().join(", ");
        for &t in cycle {
            let Some((arena, p)) = declaration_of(t) else { continue };
            let decl = arena.decl(p);
            if !is_class {
                reporter.report(decl.source, "CYCLIC_GENERIC_UPPER_BOUND", vec![rendered.clone()]);
                continue;
            }
            // For class declarations the bounds that are part of the cycle (as FE 1.0).
            let DeclKind::TypeParameter(tp) = &decl.kind else { continue };
            let bounds = original_bounds(t);
            if bounds.len() != tp.bounds.len() {
                continue;
            }
            for (bound, type_ref) in bounds.iter().zip(&tp.bounds) {
                if type_parameter_of(*bound).is_some_and(|n| cycle.contains(&n)) {
                    reporter.report(arena.type_ref(*type_ref).source, "CYCLIC_GENERIC_UPPER_BOUND", vec![rendered.clone()]);
                }
            }
        }
    }
}

/// `extractTypeParamSymbol`: `unwrapToSimpleTypeUsingLowerBound() as? ConeTypeParameterType`.
fn type_parameter_of(t: TypeId) -> Option<TypeParamId> {
    match t.lower_bound_if_flexible().kind() {
        TypeKind::TypeParameter { param, .. } => Some(*param),
        TypeKind::DefinitelyNotNull { original } => type_parameter_of(*original),
        _ => None,
    }
}
