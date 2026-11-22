//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirOuterClassArgumentsRequiredChecker.kt and `isValidTypeParameterFromOuterDeclaration`
//! (compiler/fir/semantics/.../DeclarationUtils.kt) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; the types of nested type refs are read from the arguments of
//! the resolved supertype.

use ktrs_sema::hir::{DeclKind, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, TypeParamOwner};
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::class_symbol;

/// `FirOuterClassArgumentsRequiredChecker`: a supertype (or one of its arguments) names an inner
/// class without the arguments of its outer class, where the class cannot supply them.
pub fn outer_class_arguments_required_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let Some(supertypes) = class.data().supertypes.get() else { return };
    if supertypes.len() != k.super_types.len() {
        return;
    }
    for (&type_ref, &ty) in k.super_types.iter().zip(supertypes.iter()) {
        check(ctx, d, class, type_ref, ty, reporter);
    }
}

fn check(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class: ClassSymbol, type_ref: TypeRefId, ty: TypeId, reporter: &mut Reporter<'_>) {
    let tr = d.arena.type_ref(type_ref);
    // `FirErrorTypeRef` is not checked.
    if ty.is_error() {
        return;
    }
    let ty = ty.attrs().abbreviation.unwrap_or(ty);
    let TypeRefKind::User { qualifier, .. } = &tr.kind else { return };
    if let Some(symbol) = ty.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))) {
        let written: usize = qualifier.iter().map(|p| p.type_arguments.len()).sum();
        for &parameter in symbol.data().type_parameters.iter().skip(written) {
            if !is_valid_type_parameter_from_outer_declaration(ctx, parameter, class) {
                if let Some(TypeParamOwner::Class(outer)) = parameter.data().owner.get() {
                    reporter.report(tr.source, "OUTER_CLASS_ARGUMENTS_REQUIRED", vec![crate::type_resolver::outer_class_arguments_required(*outer)]);
                }
                break;
            }
        }
    }
    // `extractArgumentsTypeRefAndSource`: the argument type refs, paired with the resolved
    // arguments when the written ones are those of the last part.
    let Some(last) = qualifier.last() else { return };
    let arguments = ty.type_arguments();
    if qualifier.iter().map(|p| p.type_arguments.len()).sum::<usize>() != last.type_arguments.len() || last.type_arguments.len() > arguments.len() {
        return;
    }
    for (written, resolved) in last.type_arguments.iter().zip(arguments.iter()) {
        if let (TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _), Some(resolved)) = (written, resolved.type_or_none()) {
            check(ctx, d, class, *t, resolved, reporter);
        }
    }
}

/// `isValidTypeParameterFromOuterDeclaration(typeParameter, declaration)`: the class, or a class
/// among its supertypes, lists the type parameter.
fn is_valid_type_parameter_from_outer_declaration(ctx: &CheckerContext<'_>, parameter: TypeParamId, declaration: ClassSymbol) -> bool {
    fn contains(ctx: &CheckerContext<'_>, parameter: TypeParamId, c: ClassSymbol, visited: &mut Vec<ClassSymbol>) -> bool {
        if visited.contains(&c) {
            return false;
        }
        visited.push(c);
        if c.data().type_parameters.contains(&parameter) {
            return true;
        }
        // An unresolved supertype: `firClassLike` is null.
        let Some(supertypes) = c.data().supertypes.get() else { return true };
        for supertype in supertypes.iter() {
            if supertype.class_id().is_none() {
                return true;
            }
            if class_symbol(ctx, *supertype).is_some_and(|s| contains(ctx, parameter, s, visited)) {
                return true;
            }
        }
        false
    }
    contains(ctx, parameter, declaration, &mut Vec::new())
}
