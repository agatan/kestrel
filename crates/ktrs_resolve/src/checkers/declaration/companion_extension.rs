//! Port of `FirCompanionExtensionChecker`
//! (compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirCompanionExtensionChecker.kt) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers, Source, Src};
use ktrs_sema::types::TypeKind;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::render_type;

/// `isCompanionExtension`: a callable with a receiver and the `companion` modifier (static).
pub(crate) fn is_companion_extension(decl: &ktrs_sema::hir::Decl) -> bool {
    let has_receiver = match &decl.kind {
        DeclKind::Function(f) => f.receiver.is_some(),
        DeclKind::Property(p) => p.receiver.is_some(),
        _ => false,
    };
    has_receiver && decl.modifiers.has(Modifiers::COMPANION)
}

/// `FirCompanionExtensionChecker`.
pub fn companion_extension_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !is_companion_extension(d.decl) {
        return;
    }
    if !ctx.language().supports(LanguageFeature::CompanionBlocksAndExtensions) {
        if let Some(keyword) = companion_modifier(ctx, d.decl.source) {
            let message = super::operator_modifier::unsupported_feature_message(LanguageFeature::CompanionBlocksAndExtensions);
            reporter.report(keyword, "UNSUPPORTED_FEATURE", vec![message]);
        }
    }
    if d.decl.modifiers.has(Modifiers::OPERATOR) && d.decl.name.as_str() != "invoke" {
        reporter.report(d.decl.source, "INAPPLICABLE_OPERATOR_MODIFIER", vec!["companion extension".into()]);
    }
    let receiver = match &d.decl.kind {
        DeclKind::Function(f) => f.receiver.as_ref(),
        DeclKind::Property(p) => p.receiver.as_ref(),
        _ => None,
    };
    let Some(receiver) = receiver else { return };
    let type_ref = d.arena.type_ref(receiver.type_ref);
    for a in receiver.annotations.iter().chain(type_ref.annotations.iter()) {
        reporter.report(d.arena.expr(*a).source, "COMPANION_EXTENSION_RECEIVER_ANNOTATED", vec![]);
    }
    let Some(Sym::Callable(symbol)) = ctx.symbol_of(d.arena, d.id) else { return };
    let Some(receiver_type) = symbol.data().signature.get().and_then(|s| s.receiver) else { return };
    if !receiver_type.type_arguments().is_empty() {
        reporter.report(type_ref.source, "COMPANION_EXTENSION_RECEIVER_WITH_TYPE_ARGUMENTS", vec![render_type(receiver_type)]);
    }
    if receiver_type.is_marked_nullable() {
        reporter.report(type_ref.source, "COMPANION_EXTENSION_NULLABLE_RECEIVER", vec![]);
    }
    let expanded = fully_expanded(ctx, receiver_type.lower_bound_if_flexible());
    if matches!(expanded.kind(), TypeKind::TypeParameter { .. }) {
        reporter.report(type_ref.source, "COMPANION_EXTENSION_RECEIVER_IS_TYPE_PARAMETER", vec![render_type(receiver_type)]);
    } else if expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::Object)) {
        reporter.report(type_ref.source, "COMPANION_EXTENSION_RECEIVER_IS_OBJECT", vec![render_type(receiver_type)]);
    }
}

/// `getModifier(KtTokens.COMPANION_KEYWORD)?.source`.
fn companion_modifier(ctx: &CheckerContext<'_>, source: Source) -> Option<Source> {
    if source.node.is_none() {
        return None;
    }
    let list = ctx.tree.first_child_of_kind(NodeId(source.node.0), K::MODIFIER_LIST)?;
    let keyword = ctx.tree.children(list).find(|&m| ctx.tree.kind(m) == K::COMPANION_KEYWORD)?;
    Some(Source::real(Src(keyword.0)))
}
