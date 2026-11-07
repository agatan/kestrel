//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! type/RedundantNullableChecker.kt and `PsiSourceNavigator.isRedundantNullable` of
//! checkers/SourceNavigator.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::symbols::ClassLikeKind;
use ktrs_syntax::kind::SyntaxKind::{NULLABLE_TYPE, TYPE_REFERENCE};
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};

/// `RedundantNullableChecker`.
pub fn redundant_nullable_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(ty) = t.ty else { return };
    // `abbreviatedTypeOrSelf`.
    let abbreviated = ty.attrs().abbreviation.unwrap_or(ty);
    if !abbreviated.is_marked_nullable() || !t.type_ref.source.is_real() {
        return;
    }
    let symbol = abbreviated.class_id().and_then(|id| ctx.r.class_like(ctx.session, id));
    if let Some(mut alias) = symbol.filter(|s| s.data().like == ClassLikeKind::TypeAlias) {
        loop {
            let Some(expanded) = ctx.r.alias_expansion(alias) else { break };
            if expanded.is_marked_nullable() {
                reporter.report(t.type_ref.source, "REDUNDANT_NULLABLE", vec![]);
                break;
            }
            match expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) {
                Some(next) if next.data().like == ClassLikeKind::TypeAlias => alias = next,
                _ => break,
            }
        }
    } else if is_redundant_nullable(ctx, t) {
        reporter.report(t.type_ref.source, "REDUNDANT_NULLABLE", vec![]);
    }
}

/// `isRedundantNullable`: the type element is `T??` (a nullable type directly in a nullable
/// type).
fn is_redundant_nullable(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>) -> bool {
    let src = t.type_ref.source.node;
    if src.is_none() {
        return false;
    }
    let tree = ctx.tree;
    let node = NodeId(src.0);
    if tree.kind(node) != TYPE_REFERENCE {
        return false;
    }
    let Some(element) = tree.child_nodes(node).find(|c| !matches!(tree.kind(*c), ktrs_syntax::kind::SyntaxKind::MODIFIER_LIST)) else { return false };
    if tree.kind(element) != NULLABLE_TYPE {
        return false;
    }
    let inner = tree.child_nodes(element).find(|c| !matches!(tree.kind(*c), ktrs_syntax::kind::SyntaxKind::QUEST | ktrs_syntax::kind::SyntaxKind::MODIFIER_LIST));
    inner.is_some_and(|i| tree.kind(i) == NULLABLE_TYPE)
}
