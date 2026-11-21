//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {type/FirArrayOfNothingTypeChecker,expression/FirArrayOfNothingExpressionChecker}.kt,
//! checkers.jvm/.../{type/FirArrayOfNullableNothingTypeChecker,
//! expression/FirArrayOfNullableNothingExpressionChecker}.kt and FirHelpers.isMalformedExpandedType
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, Source};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::TypeId;
use ktrs_sema::typesystem::type_utils::{is_nothing, is_nullable_nothing};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::features::{supports, ForbidArrayOfNothingInLhsOfClassLiteral, NullableNothingInReifiedPosition};
use crate::checkers::helpers::{fully_expanded, unwrap_smartcast};

/// `ArrayOfNothingKind`.
#[derive(Clone, Copy)]
enum Kind {
    Nothing,
    NullableNothing,
}

impl Kind {
    fn representation(self) -> &'static str {
        match self {
            Kind::Nothing => "Array<Nothing>",
            Kind::NullableNothing => "Array<Nothing?>",
        }
    }
}

/// The element type of `Array<E>` / `Array<E>?` (`isArrayTypeOrNullableArrayType`), expanded.
fn array_element(ctx: &CheckerContext<'_>, t: TypeId) -> Option<TypeId> {
    if t.class_id() != Some(standard_class_ids().array) {
        return None;
    }
    t.type_arguments().first().and_then(|p| p.type_or_none()).map(|e| fully_expanded(ctx, e))
}

/// `unsupportedArrayOfNothingKind`.
fn unsupported_array_of_nothing_kind(ctx: &CheckerContext<'_>, t: TypeId) -> Option<Kind> {
    let element = array_element(ctx, t)?;
    if is_nothing(element) {
        Some(Kind::Nothing)
    } else if is_nullable_nothing(element) && !supports(ctx.language(), NullableNothingInReifiedPosition) {
        Some(Kind::NullableNothing)
    } else {
        None
    }
}

/// `isArrayOfNullableNothing`.
fn is_array_of_nullable_nothing(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    array_element(ctx, t).is_some_and(is_nullable_nothing)
}

/// `isMalformedExpandedType`.
pub(crate) fn is_malformed_expanded_type(ctx: &CheckerContext<'_>, t: TypeId, allow_nullable_nothing: bool) -> bool {
    let expanded = fully_expanded(ctx, t);
    if expanded.class_id() == Some(standard_class_ids().array) {
        if let [argument] = expanded.type_arguments() {
            if let Some(element) = argument.type_or_none().map(|e| fully_expanded(ctx, e)) {
                if is_nothing(element) || is_nullable_nothing(element) && !allow_nullable_nothing {
                    return true;
                }
            }
        }
    }
    expanded.type_arguments().iter().filter_map(|a| a.type_or_none()).any(|a| is_malformed_expanded_type(ctx, fully_expanded(ctx, a), allow_nullable_nothing))
}

/// `FirArrayOfNothingTypeChecker` and `FirArrayOfNullableNothingTypeChecker`.
pub fn array_of_nothing_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(ty) = t.ty else { return };
    let expanded = fully_expanded(ctx, ty);
    let last = ctx.containing_declarations.last();
    // Varargs are reported by FORBIDDEN_VARARG_PARAMETER_TYPE.
    if last.is_some_and(|c| matches!(&c.decl.kind, DeclKind::ValueParameter(p) if p.is_vararg)) {
        return;
    }
    let alias = last.filter(|c| matches!(c.decl.kind, DeclKind::TypeAlias { .. }));
    // A type alias reports TYPEALIAS_EXPANDS_TO_ARRAY_OF_NOTHINGS.
    if alias.is_none() {
        if let Some(kind) = unsupported_array_of_nothing_kind(ctx, expanded) {
            reporter.report(t.type_ref.source, "UNSUPPORTED", vec![format!("'{}' is an invalid array type.", kind.representation())]);
        }
    }
    if supports(ctx.language(), NullableNothingInReifiedPosition) && is_array_of_nullable_nothing(ctx, expanded) {
        let alias_expansion = alias.and_then(|c| match c.symbol {
            Some(crate::checkers::context::Sym::Class(a)) => a.data().alias_expansion.get().copied(),
            _ => None,
        });
        if alias.is_none() || alias_expansion.is_some_and(|e| is_malformed_expanded_type(ctx, e, false)) {
            reporter.report(t.type_ref.source, "UNSUPPORTED", vec!["'Array<Nothing?>' is not supported on the JVM.".into()]);
        }
    }
}

/// Both `checkTypeAndTypeArguments`; `warning`: the factory replacing UNSUPPORTED while the
/// deprecating feature is disabled.
fn check_type_and_type_arguments(ctx: &CheckerContext<'_>, t: TypeId, source: Source, nullable: bool, warning: Option<&'static str>, reporter: &mut Reporter<'_>) {
    let expanded = fully_expanded(ctx, t);
    let message = if nullable {
        is_array_of_nullable_nothing(ctx, expanded).then(|| "'Array<Nothing?>' is not supported on the JVM.".to_string())
    } else {
        unsupported_array_of_nothing_kind(ctx, expanded).map(|kind| format!("Expression cannot have a type of '{}'.", kind.representation()))
    };
    match message {
        Some(message) => reporter.report(source, warning.unwrap_or("UNSUPPORTED"), vec![message]),
        None => {
            for argument in expanded.type_arguments().iter().filter_map(|a| a.type_or_none()) {
                check_type_and_type_arguments(ctx, argument, source, nullable, warning, reporter);
            }
        }
    }
}

/// `FirArrayOfNothingQualifiedChecker` and `FirArrayOfNullableNothingQualifiedChecker`.
pub fn array_of_nothing_qualified_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } | ExprKind::ComponentCall { callee, .. } => callee,
        _ => return,
    };
    let source = match callee {
        Reference::ResolvedNamed { source, .. } | Reference::Named { source, .. } | Reference::Resolved { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        _ => return,
    };
    let Some(ty) = e.expr.ty else { return };
    check_type_and_type_arguments(ctx, ty, source, false, None, reporter);
    if supports(ctx.language(), NullableNothingInReifiedPosition) {
        check_type_and_type_arguments(ctx, ty, source, true, None, reporter);
    }
}

/// `FirArrayOfNothingClassLiteralChecker` and `FirArrayOfNullableNothingClassLiteralChecker`.
pub fn array_of_nothing_class_literal_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::GetClass { argument } = &e.expr.kind else { return };
    let qualifier = unwrap_smartcast(e.at(*argument));
    if !matches!(qualifier.expr.kind, ExprKind::ResolvedQualifier(_)) {
        return;
    }
    let Some(ty) = e.expr.ty else { return };
    let warning = (!supports(ctx.language(), ForbidArrayOfNothingInLhsOfClassLiteral)).then_some("UNSUPPORTED_ARRAY_OF_NOTHING_IN_CLASS_LITERAL_LHS");
    check_type_and_type_arguments(ctx, ty, qualifier.expr.source, false, warning, reporter);
    check_type_and_type_arguments(ctx, ty, qualifier.expr.source, true, warning, reporter);
}
