//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/type/
//! FirDefinitelyNotNullableChecker.kt and `isLeftValidForDefinitelyNotNullable` of
//! fir/types/TypeUtils.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust. The
//! types of the two parts are not kept: the type of the intersection is `T & Any` of the left type
//! parameter, or an error type when the left part is no type parameter. Not ported:
//! INCORRECT_RIGHT_COMPONENT_OF_INTERSECTION (`rightType.coneType.isAny`).

use ktrs_sema::hir::TypeRefKind;
use ktrs_sema::types::{ErrorKind, TypeKind};

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};

/// `FirDefinitelyNotNullableChecker` (`FirIntersectionTypeRefChecker`).
pub fn definitely_not_nullable_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let TypeRefKind::Intersection { left, nullable, .. } = t.type_ref.kind else { return };
    if nullable {
        reporter.report(t.type_ref.source, "NULLABLE_ON_DEFINITELY_NOT_NULLABLE", vec![]);
    }
    // `leftType.coneType`: a type parameter type that can be null and is not marked nullable.
    let left_valid = match t.ty.map(|t| t.kind()) {
        Some(TypeKind::DefinitelyNotNull { original }) => {
            matches!(original.kind(), TypeKind::TypeParameter { .. }) && !original.is_marked_nullable() && ctx.with_types(|c| c.can_be_null(*original, false))
        }
        Some(TypeKind::Error { kind, .. }) => !matches!(&**kind, ErrorKind::Other(reason) if &**reason == "forbidden intersection"),
        _ => true,
    };
    if !left_valid {
        reporter.report(t.arena.type_ref(left).source, "INCORRECT_LEFT_COMPONENT_OF_INTERSECTION", vec![]);
    }
}
