//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/type/
//! {FirSuspendModifierChecker,FirStarProjectionModifierChecker,FirInOutProjectionModifierChecker}.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; modifiers are read from the
//! CST.

use ktrs_sema::hir::{Source, Src, TypeProjectionRef, TypeRefKind};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};

/// `FirSuspendModifierChecker`.
pub fn suspend_modifier_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    // Source type refs only (`FirUnresolvedTypeRef`: dynamic, user and function type refs).
    let function_type = match &t.type_ref.kind {
        TypeRefKind::Function { nullable, .. } => Some(*nullable),
        TypeRefKind::User { .. } | TypeRefKind::Dynamic { .. } | TypeRefKind::Intersection { .. } => None,
        _ => return,
    };
    let source = t.type_ref.source;
    if source.node.is_none() {
        return;
    }
    let tree = ctx.tree;
    let Some(list) = tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST) else { return };
    let mut suspends = tree.children(list).filter(|c| tree.kind(*c) == K::SUSPEND_KEYWORD);
    let Some(first) = suspends.next() else { return };
    let first_source = Source::real(Src(first.0));
    // `suspend` on a non-function type, or on a nullable function type (`suspend (() -> Int)?`;
    // in `(suspend () -> Int)?` the modifier belongs to the nested NULLABLE_TYPE).
    if function_type != Some(false) {
        reporter.report(first_source, "WRONG_MODIFIER_TARGET", vec!["suspend".into(), "non-functional type".into()]);
    } else if suspends.next().is_some() {
        reporter.report(first_source, "REPEATED_MODIFIER", vec!["suspend".into()]);
    }
}

/// `FirStarProjectionModifierChecker` and `FirInOutProjectionModifierChecker`.
pub fn projection_modifier_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let TypeRefKind::User { qualifier, .. } = &t.type_ref.kind else { return };
    let tree = ctx.tree;
    for part in qualifier.iter() {
        for argument in part.type_arguments.iter() {
            let source = match argument {
                TypeProjectionRef::Star(s) | TypeProjectionRef::Placeholder(s) | TypeProjectionRef::Invariant(_, s) | TypeProjectionRef::In(_, s) | TypeProjectionRef::Out(_, s) => *s,
            };
            if let TypeProjectionRef::Star(_) = argument {
                if !source.node.is_none() && source.is_real() {
                    if let Some(list) = tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST) {
                        for modifier in tree.children(list).filter(|c| {
                            let k = tree.kind(*c);
                            k.is_soft_keyword() || k == K::IN_KEYWORD || k == K::FUN_KEYWORD
                        }) {
                            reporter.report(Source::real(Src(modifier.0)), "WRONG_MODIFIER_TARGET", vec![tree.node_text(modifier).to_string(), "star projection".into()]);
                        }
                    }
                }
            }
            crate::checkers::declaration::modifier::check_projection_modifiers_compatibility(ctx, source, reporter);
        }
    }
}
