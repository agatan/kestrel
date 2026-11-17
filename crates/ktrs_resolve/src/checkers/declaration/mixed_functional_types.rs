//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirMixedFunctionalTypesInSupertypesChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Only the built-in function kinds exist without compiler plugins, so
//! MIXING_FUNCTIONAL_KINDS_IN_SUPERTYPES cannot occur.

use ktrs_sema::hir::DeclKind;
use ktrs_sema::standard::FunctionTypeKind;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};

/// `FirMixedFunctionalTypesInSupertypesChecker.Regular` / `.ForExpectClass`.
pub fn mixed_functional_types_in_supertypes_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)) {
        return;
    }
    let Some(class) = d.class() else { return };
    // `lookupSuperTypes(lookupInterfaces = true, deep = true)`.
    let (mut function, mut suspend) = (false, false);
    let mut visited = vec![class];
    let mut stack = vec![class];
    while let Some(c) = stack.pop() {
        for t in ctx.r.supertypes(c) {
            let t = ctx.with_types(|tc| tc.fully_expanded_type(*t));
            match ctx.with_types(|tc| tc.function_type_kind(t)).map(FunctionTypeKind::non_reflect_kind) {
                Some(FunctionTypeKind::Function) => function = true,
                Some(FunctionTypeKind::SuspendFunction) => suspend = true,
                _ => {}
            }
            if let Some(s) = t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) {
                if !visited.contains(&s) {
                    visited.push(s);
                    stack.push(s);
                }
            }
        }
    }
    if function && suspend {
        reporter.report(d.decl.source, "MIXING_SUSPEND_AND_NON_SUSPEND_SUPERTYPES", vec![]);
    }
}
