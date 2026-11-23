//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! {expression/FirJavaClassInheritsKtPrivateClassExpressionChecker,
//! declaration/FirJavaClassInheritsKtPrivateClassDeclarationChecker}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. Upstream reads `inheritedKtPrivateCls`, which
//! `FirSignatureEnhancement` stores on every function and constructor it hands out from the scope
//! of a Java class with a private Kotlin class among its supertypes; here the Java class whose
//! scope supplies the callee is found from the receiver of the access.

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, Visibility};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::TypeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::features::{supports, ProhibitJavaClassInheritingPrivateKotlinClass};
use crate::checkers::helpers::class_symbol;

/// `fir.effectiveVisibility.privateApi`: private or local, itself or through a container.
fn is_private_api(ctx: &CheckerContext<'_>, class: ClassSymbol) -> bool {
    let mut current = Some(class);
    while let Some(c) = current {
        if c.class_id().is_local() || matches!(ctx.r.class_status(c).visibility, Visibility::Private | Visibility::PrivateToThis | Visibility::Local) {
            return true;
        }
        current = c.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o));
    }
    false
}

/// `privateKtSuperClass` of a Java class: the first of its supertypes (transitive) that is a
/// Kotlin class with a private effective visibility.
fn private_kt_super_class(ctx: &CheckerContext<'_>, owner: ClassSymbol) -> Option<TypeId> {
    if !owner.data().origin.is_java() {
        return None;
    }
    let mut visited: Vec<ClassSymbol> = vec![owner];
    let mut queue: std::collections::VecDeque<ClassSymbol> = std::collections::VecDeque::from([owner]);
    while let Some(c) = queue.pop_front() {
        let Some(supertypes) = c.data().supertypes.get() else { continue };
        for &t in supertypes.iter() {
            let Some(s) = class_symbol(ctx, t) else { continue };
            if visited.contains(&s) {
                continue;
            }
            visited.push(s);
            if !s.data().origin.is_java() && is_private_api(ctx, s) {
                return Some(t);
            }
            queue.push_back(s);
        }
    }
    None
}

/// The Java class whose scope supplies a member reached through `class`: the class itself, or
/// for a Kotlin class the Java class among its supertypes on the way to `declaring`.
fn supplying_java_class(ctx: &CheckerContext<'_>, class: ClassSymbol, declaring: Option<ClassSymbol>, visited: &mut Vec<ClassSymbol>) -> Option<ClassSymbol> {
    if visited.contains(&class) {
        return None;
    }
    visited.push(class);
    if class.data().origin.is_java() {
        return Some(class);
    }
    // The member is the Kotlin class's own, or inherited without a Java class in between.
    if Some(class) == declaring {
        return None;
    }
    let supertypes = class.data().supertypes.get()?;
    supertypes.iter().filter_map(|t| class_symbol(ctx, *t)).find_map(|s| supplying_java_class(ctx, s, declaring, visited))
}

fn report(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, callee: CallableSymbol, owner: ClassSymbol, reporter: &mut Reporter<'_>) {
    let Some(private) = private_kt_super_class(ctx, owner) else { return };
    // A static method has no dispatch class: the class of its callable id.
    let Some(containing) = crate::member_scopes::containing_class_lookup_tag(callee).or(callee.data().id.class) else { return };
    reporter.report(e.expr.source, "JAVA_CLASS_INHERITS_KT_PRIVATE_CLASS", vec![crate::member_scopes::fir_class_id_string(containing), crate::checkers::renderers::render_type(private)]);
}

/// `FirJavaClassInheritsKtPrivateClassExpressionChecker` and, for delegated constructor calls,
/// `FirJavaClassInheritsKtPrivateClassDeclarationChecker`.
pub fn java_class_inherits_kt_private_class_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if !supports(ctx.language(), ProhibitJavaClassInheritingPrivateKotlinClass) {
        return;
    }
    let (callee, explicit_receiver, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, explicit_receiver, resolved, .. } | ExprKind::Call { callee, explicit_receiver, resolved, .. } | ExprKind::CallableReference { callee, explicit_receiver, resolved, .. } => {
            (callee, *explicit_receiver, resolved.as_deref())
        }
        ExprKind::DelegatedConstructorCall { callee, resolved, .. } => (callee, None, resolved.as_deref()),
        _ => return,
    };
    let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(function), .. } = callee else { return };
    // Only Java methods and constructors carry `inheritedKtPrivateCls`.
    let class_of = |id| ctx.r.class_like(ctx.session, id).filter(|c: &ClassSymbol| matches!(c.data().like, ClassLikeKind::Class(_)));
    match function.kind() {
        CallableKind::Constructor => {
            let Some(owner) = function.data().dispatch_class.or(function.data().id.class).and_then(class_of) else { return };
            report(ctx, e, *function, owner, reporter);
        }
        CallableKind::Function => {
            let declaring = crate::member_scopes::containing_class_lookup_tag(*function).or(function.data().id.class).and_then(class_of);
            // The class the member is reached through: the type of the dispatch receiver, or the
            // qualifier of a static call.
            // A class qualifier as receiver (a static call) is the class, not a value of a type.
            let qualifier_class = |r: ktrs_sema::hir::ExprId| match &crate::checkers::helpers::unwrap_smartcast(e.at(r)).expr.kind {
                ExprKind::ResolvedQualifier(q) if q.accessed_object.is_none() => q.symbol.filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))),
                _ => None,
            };
            let receiver_class = resolved
                .and_then(|r| r.dispatch_receiver)
                .and_then(|r| qualifier_class(r).or_else(|| e.at(r).ty().and_then(|t| class_symbol(ctx, t))))
                .or_else(|| {
                    explicit_receiver.and_then(|r| match &crate::checkers::helpers::unwrap_smartcast(e.at(r)).expr.kind {
                        ExprKind::ResolvedQualifier(q) => q.symbol.filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))),
                        _ => None,
                    })
                })
                .or(declaring);
            let Some(receiver_class) = receiver_class else { return };
            let Some(owner) = supplying_java_class(ctx, receiver_class, declaring, &mut Vec::new()) else { return };
            report(ctx, e, *function, owner, reporter);
        }
        _ => {}
    }
}
