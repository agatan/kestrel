//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {FirUnderscoreHelpers,expression/FirUnderscoreChecker,
//! declaration/FirReservedUnderscoreDeclarationChecker}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; raw names are read from the CST. Not ported: import aliases.

use ktrs_sema::hir::{DeclKind, Desugaring, ExprKind, Reference, ResolvedSymbol, Source, SrcKind, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::symbols::CallableKind;
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::positioning::Strategy;

/// `CharSequence.isUnderscore`.
fn is_underscore(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b == b'_')
}

/// `getRawIdentifier()` of a reference or name source: the identifier as written.
fn raw_identifier<'a>(ctx: &'a CheckerContext<'_>, source: Source) -> Option<&'a str> {
    if source.node.is_none() {
        return None;
    }
    let mut node = NodeId(source.node.0);
    // The selector of a qualified expression.
    while matches!(ctx.tree.kind(node), K::DOT_QUALIFIED_EXPRESSION | K::SAFE_ACCESS_EXPRESSION) {
        node = ctx.tree.children(node).filter(|c| !ctx.tree.kind(*c).is_trivia()).last()?;
    }
    // The callee of a call (the reference of an implicit `invoke` receiver has the call's node).
    if ctx.tree.kind(node) == K::CALL_EXPRESSION {
        node = ctx.tree.children(node).find(|c| !ctx.tree.kind(*c).is_trivia())?;
    }
    Some(ctx.tree.node_text(node))
}

/// `checkUnderscoreDiagnostics(source, isExpression)`.
fn check_underscore(ctx: &CheckerContext<'_>, source: Source, is_expression: bool, reporter: &mut Reporter<'_>) {
    if !(source.kind == SrcKind::Real || source.kind == SrcKind::Desugared(Desugaring::ReferenceInAtomicQualifiedAccess)) {
        return;
    }
    if raw_identifier(ctx, source).is_some_and(is_underscore) {
        let factory = if is_expression { "UNDERSCORE_USAGE_WITHOUT_BACKTICKS" } else { "UNDERSCORE_IS_RESERVED" };
        reporter.report_positioned(source, factory, vec![], Strategy::ReferencedNameByQualified);
    }
}

/// `checkTypeRefForUnderscore`; `ty`: the resolved type of the ref (an unresolved ref is a
/// `FirErrorTypeRef`, which is not checked).
pub(crate) fn check_type_ref(ctx: &CheckerContext<'_>, arena: Arena<'_>, type_ref: TypeRefId, ty: Option<ktrs_sema::types::TypeId>, reporter: &mut Reporter<'_>) {
    let tr = arena.type_ref(type_ref);
    let Some(ty) = tr.ty.or(ty).filter(|t| !t.is_error()) else { return };
    let TypeRefKind::User { qualifier, .. } = &tr.kind else { return };
    let last = qualifier.len().saturating_sub(1);
    for (i, part) in qualifier.iter().enumerate() {
        check_underscore(ctx, part.source, true, reporter);
        // The resolved arguments of the written ones (those of the last part, when they pair).
        let written = ty.attrs().abbreviation.unwrap_or(ty);
        let resolved = if i == last && written.type_arguments().len() == part.type_arguments.len() { Some(written.type_arguments()) } else { None };
        for (j, argument) in part.type_arguments.iter().enumerate() {
            match argument {
                TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _) => {
                    check_type_ref(ctx, arena, *t, resolved.and_then(|r| r[j].type_or_none()), reporter)
                }
                TypeProjectionRef::Star(source) | TypeProjectionRef::Placeholder(source) => check_underscore(ctx, *source, true, reporter),
            }
        }
    }
}

/// `FirUnderscoreChecker`.
pub fn underscore_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::CallableReference { callee, .. } => callee,
        // A call: only when the name of the resolved function (the class, for a constructor)
        // is an underscore name. An implicit `invoke`: when the name of its reference is one;
        // upstream that reference keeps the written name (`____` of `____()`), here it is the
        // name of the invoked variable, the receiver access built for it (whose own fake source
        // is not checked).
        ExprKind::Call { callee, is_implicit_invoke, explicit_receiver, .. } => {
            if *is_implicit_invoke {
                let receiver_name = explicit_receiver.map(|r| e.at(r)).and_then(|r| match &r.expr.kind {
                    ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { name, .. }, .. } if r.expr.source.kind == SrcKind::Desugared(Desugaring::ImplicitInvokeCall) => Some(*name),
                    ExprKind::QualifiedAccess { callee: Reference::ResolvedError(x), .. } if r.expr.source.kind == SrcKind::Desugared(Desugaring::ImplicitInvokeCall) => Some(x.name),
                    _ => None,
                });
                if !receiver_name.is_some_and(|n| is_underscore(n.as_str())) {
                    return;
                }
                let source = match callee {
                    Reference::ResolvedNamed { source, .. } => *source,
                    Reference::ResolvedError(r) => r.source,
                    _ => return,
                };
                return check_underscore(ctx, source, true, reporter);
            }
            let function = match callee {
                Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
                Reference::ResolvedError(r) => match r.symbol {
                    ResolvedSymbol::Callable(c) => c,
                    _ => return,
                },
                _ => return,
            };
            let name = match function.kind() {
                CallableKind::Constructor => function.data().dispatch_class.map(|c| c.short_name()),
                CallableKind::Function => Some(function.data().id.name),
                _ => None,
            };
            if !name.is_some_and(|n| is_underscore(n.as_str())) {
                return;
            }
            callee
        }
        ExprKind::ResolvedQualifier(_) => return check_underscore(ctx, e.expr.source, true, reporter),
        // An annotation call is a call of the constructor, whose name is the class's.
        ExprKind::AnnotationCall { callee_source, .. } => {
            let class = crate::checkers::declaration::annotation_target::annotation_class(ctx, e.arena, e.id).and_then(|t| crate::checkers::helpers::fully_expanded(ctx, t).class_id());
            if class.is_some_and(|c| is_underscore(c.short_name().as_str())) {
                check_underscore(ctx, *callee_source, true, reporter);
            }
            return;
        }
        _ => return,
    };
    let source = match callee {
        Reference::ResolvedNamed { source, .. } | Reference::Named { source, .. } | Reference::Resolved { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        // `FirErrorNamedReference`, `this`, `super`.
        _ => return,
    };
    check_underscore(ctx, source, true, reporter);
}

/// `FirReservedUnderscoreDeclarationChecker`.
pub fn reserved_underscore_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    match &d.decl.kind {
        DeclKind::Class(_) | DeclKind::TypeAlias { .. } => report_if_underscore(ctx, d.arena, d.decl, d.symbol, false, reporter),
        DeclKind::Property(p) if !p.is_catch_parameter => report_if_underscore(ctx, d.arena, d.decl, d.symbol, false, reporter),
        DeclKind::TypeParameter(tp) => {
            report_if_underscore(ctx, d.arena, d.decl, d.symbol, false, reporter);
            let bounds = match d.symbol {
                Some(crate::checkers::context::Sym::TypeParameter(t)) => t.data().bounds.get().filter(|b| b.len() == tp.bounds.len()),
                _ => None,
            };
            for (i, &bound) in tp.bounds.iter().enumerate() {
                check_type_ref(ctx, d.arena, bound, bounds.map(|b| b[i]), reporter);
            }
        }
        DeclKind::Function(f) => {
            report_if_underscore(ctx, d.arena, d.decl, d.symbol, false, reporter);
            parameters(ctx, d, &f.value_parameters, false, reporter);
        }
        DeclKind::Constructor(c) => parameters(ctx, d, &c.value_parameters, false, reporter),
        DeclKind::AnonymousFunction(f) => parameters(ctx, d, &f.value_parameters, true, reporter),
        DeclKind::PropertyAccessor(a) => parameters(ctx, d, &a.value_parameters, true, reporter),
        _ => {}
    }
}

fn parameters(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, parameters: &[ktrs_sema::hir::DeclId], single_allowed: bool, reporter: &mut Reporter<'_>) {
    for &p in parameters {
        report_if_underscore(ctx, d.arena, d.arena.decl(p), ctx.symbol_of(d.arena, p), single_allowed, reporter);
    }
}

/// `reportIfUnderscore`.
fn report_if_underscore(ctx: &CheckerContext<'_>, arena: Arena<'_>, decl: &ktrs_sema::hir::Decl, symbol: Option<crate::checkers::context::Sym>, single_allowed: bool, reporter: &mut Reporter<'_>) {
    let source = decl.source;
    // `SpecialNames.UNDERSCORE_FOR_UNUSED_VAR` properties are not reported.
    let unused_variable = matches!(decl.kind, DeclKind::Property(_)) && decl.name.is_special();
    if source.kind == SrcKind::Real && !source.node.is_none() && !unused_variable {
        let node = NodeId(source.node.0);
        let raw = ctx.tree.children(node).find(|c| ctx.tree.kind(*c) == K::IDENTIFIER).map(|c| ctx.tree.node_text(c));
        if raw.is_some_and(|r| is_underscore(r) && !(single_allowed && r == "_")) {
            reporter.report(source, "UNDERSCORE_IS_RESERVED", vec![]);
        }
    }
    let symbol = match symbol {
        Some(crate::checkers::context::Sym::Callable(c)) => Some(c),
        _ => None,
    };
    match &decl.kind {
        DeclKind::ValueParameter(p) => check_type_ref(ctx, arena, p.type_ref, symbol.and_then(|c| c.data().return_type.get().copied()), reporter),
        DeclKind::Function(f) => {
            check_type_ref(ctx, arena, f.return_type, symbol.and_then(|c| c.data().return_type.get().copied()), reporter);
            if let Some(receiver) = &f.receiver {
                check_type_ref(ctx, arena, receiver.type_ref, symbol.and_then(|c| c.data().signature.get()).and_then(|s| s.receiver), reporter);
            }
        }
        _ => {}
    }
}
