//! Port of FirMemberFunctionsChecker, FirNonMemberFunctionsChecker and
//! FirInfixFunctionDeclarationChecker from compiler/fir/checkers/checkers.common/src/org/
//! jetbrains/kotlin/fir/analysis/checkers/declaration of the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License
//! 2.0). Modified: translated to Rust; resolved status and written modifiers are kept distinct.

use ktrs_sema::hir::{ClassKind, DeclKind, Modality, Modifiers, Visibility};
use ktrs_sema::symbols::status_flags as sf;
use crate::checkers::context::{CheckerContext, DeclNode, Reporter};

pub fn function_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Function(f) = &d.decl.kind else { return };
    if !d.decl.source.is_real() { return; }
    let Some(symbol) = d.callable() else { return };
    let Some(status) = symbol.data().status.get() else { return };
    let modifiers = d.decl.modifiers;
    let has_abstract = modifiers.has(Modifiers::ABSTRACT);
    // Upstream member checks use the nearest class, including for functions local to a
    // member body; non-member checks independently use containingClassLookupTag.
    let member = symbol.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id));
    if let Some(owner) = ctx.containing_class().and_then(|c| match c.symbol { Some(crate::checkers::context::Sym::Class(c)) => Some(c), _ => None }) {
        let owner_status = ctx.r.class_status(owner);
        let interface = ctx.r.class_kind(owner) == Some(ClassKind::Interface);
        let can_have_abstract = matches!(owner_status.modality, Modality::Abstract | Modality::Sealed) || interface || ctx.r.class_kind(owner) == Some(ClassKind::EnumClass);
        if status.modality == Modality::Abstract || has_abstract {
            if !can_have_abstract {
                reporter.report(d.decl.source, "ABSTRACT_FUNCTION_IN_NON_ABSTRACT_CLASS", vec![d.decl.name.as_str().into(), owner.class_id().short_name().as_str().into()]);
            }
            if f.body.is_some() { reporter.report(d.decl.source, "ABSTRACT_FUNCTION_WITH_BODY", vec![d.decl.name.as_str().into()]); }
        }
        if f.body.is_none() {
            if interface {
                if matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) {
                    reporter.report(d.decl.source, "PRIVATE_FUNCTION_WITH_NO_BODY", vec![d.decl.name.as_str().into()]);
                }
            } else if !has_abstract && !status.has(sf::EXTERNAL | sf::EXPECT) && !owner_status.has(sf::EXTERNAL | sf::EXPECT) {
                reporter.report(d.decl.source, "NON_ABSTRACT_FUNCTION_WITH_NO_BODY", vec![d.decl.name.as_str().into()]);
            }
        }
    }
    if member.is_none() && f.body.is_none() && !has_abstract && !status.has(sf::EXTERNAL | sf::EXPECT) {
        reporter.report(d.decl.source, "NON_MEMBER_FUNCTION_NO_BODY", vec![d.decl.name.as_str().into()]);
    }
    if modifiers.has(Modifiers::INFIX) && (f.value_parameters.len() != 1 || member.is_none() && f.receiver.is_none() || f.value_parameters.iter().any(|p| matches!(&d.arena.decl(*p).kind, DeclKind::ValueParameter(v) if v.is_vararg))) {
        reporter.report(d.decl.source, "INAPPLICABLE_INFIX_MODIFIER", vec![]);
    }
}
