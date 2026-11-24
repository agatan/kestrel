//! Receiver-identity part of FirSuspendCallChecker.kt and isRestrictSuspensionReceiver of
//! compiler/fir/semantics.api/.../declarations/FirAnnotationUtils.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust. An incomplete receiver type is left
//! unchecked.

use ktrs_sema::hir::{DeclKind, ExprId, ExprKind, Reference, ThisOwner};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::types::{attr_flags, TypeId, TypeKind};
use crate::checkers::context::{CheckerContext, Containing, ExprNode, Sym};
use crate::checkers::helpers::{fully_expanded, resolved_callable, unwrap_smartcast};

pub type Memo = std::cell::RefCell<rustc_hash::FxHashMap<TypeId, Option<bool>>>;

fn any_restricted(ctx: &CheckerContext<'_>, types: &[TypeId]) -> Option<bool> {
    let mut unknown = false;
    for &ty in types {
        match is_restricted(ctx, ty) {
            Some(true) => return Some(true),
            None => unknown = true,
            _ => {}
        }
    }
    if unknown { None } else { Some(false) }
}

fn is_restricted(ctx: &CheckerContext<'_>, ty: TypeId) -> Option<bool> {
    if let Some(&value) = ctx.restricted_suspension.borrow().get(&ty) { return value; }
    // Inconsistent cyclic types cannot establish that a suspension is illegal.
    ctx.restricted_suspension.borrow_mut().insert(ty, None);
    let expanded = fully_expanded(ctx, ty);
    let value = match expanded.kind() {
        TypeKind::Class { class, .. } => {
            let class = ctx.r.class_like(ctx.session, *class)?;
            let annotations = class.data().annotations.get()?;
            if annotations.iter().any(|a| a.class_id == standard_class_ids().annotations.restricts_suspension) {
                Some(true)
            } else {
                any_restricted(ctx, ctx.r.supertypes(class))
            }
        }
        TypeKind::TypeParameter { param, .. } => any_restricted(ctx, param.data().bounds.get()?),
        TypeKind::Flexible { upper, .. } => is_restricted(ctx, *upper),
        TypeKind::DefinitelyNotNull { original } => is_restricted(ctx, *original),
        TypeKind::Captured { constructor, .. } => any_restricted(ctx, constructor.data().supertypes.get()?),
        TypeKind::Intersection { types, .. } => any_restricted(ctx, types),
        TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } | TypeKind::Error { .. } => None,
        _ => Some(false),
    };
    ctx.restricted_suspension.borrow_mut().insert(ty, value);
    value
}

/// `sameInstanceOfReceiver`. A context parameter (`owner` is the function and its index) is
/// the implicit receiver bound to the parameter's own symbol, or an access of the parameter.
fn same_receiver(e: ExprNode<'_>, owner: ThisOwner) -> bool {
    let e = unwrap_smartcast(e);
    let parameter = match owner {
        ThisOwner::ContextReceiver(function, index) => function.data().signature.get().and_then(|s| s.context_parameters.get(index as usize)).and_then(|p| p.symbol),
        _ => None,
    };
    if let ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } = &e.expr.kind {
        return t.bound == Some(owner) || matches!((t.bound, parameter), (Some(ThisOwner::ContextReceiver(bound, _)), Some(p)) if bound == p);
    }
    parameter.is_some_and(|p| resolved_callable(&e) == Some(p))
}

pub fn allowed(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, enclosing: &Containing<'_>, called: CallableSymbol) -> Option<bool> {
    let Some(Sym::Callable(function)) = enclosing.symbol else { return None };
    let signature = function.data().signature.get();
    let (extension, contexts): (Option<TypeId>, Vec<TypeId>) = match &enclosing.decl.kind {
        DeclKind::AnonymousFunction(f) => {
            let ty = fully_expanded(ctx, f.resolved.as_ref()?.function_type);
            let attrs = ty.attrs();
            let contexts = attrs.context_function_type_params as usize;
            let arguments = ty.type_arguments();
            let context_types = arguments.iter().take(contexts).map(|p| p.type_or_none()).collect::<Option<Vec<_>>>()?;
            let extension = if attrs.flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0 { Some(arguments.get(contexts)?.type_or_none()?) } else { None };
            (extension, context_types)
        }
        _ => {
            let signature = signature?;
            (signature.receiver, signature.context_parameters.iter().map(|p| p.ty).collect())
        }
    };
    // Header context parameters do not all have symbol identities in the current HIR.
    // A matching type alone cannot prove whether the expression is that same receiver.
    if !contexts.is_empty() && !signature.is_some_and(|s| s.context_parameters.len() == contexts.len() && s.context_parameters.iter().all(|p| p.symbol.is_some())) {
        return None;
    }
    let dispatch_owner = match function.data().dispatch_class {
        Some(id) => Some(ThisOwner::Class(ctx.r.class_like(ctx.session, id)?)),
        None => None,
    };
    let mut owners = Vec::new();
    owners.extend(dispatch_owner);
    if extension.is_some() { owners.push(ThisOwner::ExtensionReceiver(function)); }
    owners.extend((0..contexts.len()).map(|i| ThisOwner::ContextReceiver(function, i as u32)));
    let mut restricted_owners = Vec::new();
    if let Some(ty) = extension {
        if is_restricted(ctx, ty)? { restricted_owners.push(ThisOwner::ExtensionReceiver(function)); }
    }
    for (i, &ty) in contexts.iter().enumerate() {
        if is_restricted(ctx, ty)? { restricted_owners.push(ThisOwner::ContextReceiver(function, i as u32)); }
    }
    let resolved = match &e.expr.kind {
        ExprKind::Call { resolved, .. } | ExprKind::QualifiedAccess { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => resolved.as_deref()?,
        _ => return None,
    };
    let mut dispatch = resolved.dispatch_receiver;
    let mut extension_receiver = resolved.extension_receiver;
    let mut context_receivers: Vec<(ExprId, TypeId)> = Vec::new();
    let called_signature = called.data().signature.get()?;
    let mut extension_type = called_signature.receiver;
    // `this is FirImplicitInvokeCall && dispatchReceiver.resolvedType.isSuspendOrKSuspendFunctionType`.
    let invoked_function_type = match &e.expr.kind {
        ExprKind::Call { is_implicit_invoke: true, .. } => dispatch.and_then(|d| e.at(d).ty()).map(|t| fully_expanded(ctx, t)).filter(|t| {
            matches!(
                t.class_id().and_then(ktrs_sema::standard::FunctionTypeKind::of_class_id),
                Some(ktrs_sema::standard::FunctionTypeKind::SuspendFunction | ktrs_sema::standard::FunctionTypeKind::KSuspendFunction)
            )
        }),
        _ => None,
    };
    if let (Some(ty), ExprKind::Call { arguments, explicit_receiver, .. }) = (invoked_function_type, &e.expr.kind) {
        // `computeReceiversInfo` for an implicit invoke of a suspend function type: the context
        // and receiver arguments are the first value arguments (`a.foo()` is `foo.invoke(a)`).
        let contexts = ty.attrs().context_function_type_params as usize;
        let is_extension = ty.attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0;
        let mapped: Vec<ExprId> = match resolved.argument_mapping.as_ref() {
            Some(m) => m.iter().map(|a| a.expr).collect(),
            None => arguments.iter().map(|a| a.expr).collect(),
        };
        // The receiver is kept apart from the value arguments when it was written as one.
        let receiver_apart = resolved.extension_receiver.filter(|r| Some(*r) != dispatch);
        // Likewise the context arguments of a contextual function type.
        let contexts_apart: &[ExprId] = if contexts != 0 && mapped.len() + usize::from(receiver_apart.is_some()) + contexts == ty.type_arguments().len().saturating_sub(1) { &resolved.context_arguments } else { &[] };
        let all: Vec<ExprId> = contexts_apart.iter().copied().chain(receiver_apart).chain(mapped.iter().copied()).collect();
        // `isCaseMissedByK1` (KT-65272): `testLambda(TestScope)` passes the receiver as a
        // value argument and is not checked.
        let explicit_is_extension = explicit_receiver.and_then(|r| e.at(r).ty()).is_some_and(|t| fully_expanded(ctx, t).attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0);
        if explicit_is_extension && !e.expr.source.node.is_none() {
            let node = ktrs_syntax::NodeId(e.expr.source.node.0);
            if let Some(list) = ctx.tree.first_child_of_kind(node, ktrs_syntax::SyntaxKind::VALUE_ARGUMENT_LIST) {
                let visual = ctx.tree.children(list).filter(|c| ctx.tree.kind(*c) == ktrs_syntax::SyntaxKind::VALUE_ARGUMENT).count();
                if visual + 1 != all.len() - contexts_apart.len() {
                    return Some(true);
                }
            }
        }
        dispatch = None;
        extension_receiver = None;
        extension_type = None;
        if contexts != 0 || is_extension {
            let type_arguments = ty.type_arguments();
            // The context arguments of this invoke are not all recorded: left unchecked.
            if all.len() < contexts + usize::from(is_extension) {
                return None;
            }
            for (i, &argument) in all.iter().take(contexts).enumerate() {
                context_receivers.push((argument, type_arguments.get(i)?.type_or_none()?));
            }
            if is_extension {
                extension_receiver = all.get(contexts).copied();
                extension_type = type_arguments.get(contexts).and_then(|p| p.type_or_none());
            }
        }
    } else {
        if resolved.context_arguments.len() != called_signature.context_parameters.len() { return None; }
        context_receivers.extend(resolved.context_arguments.iter().copied().zip(called_signature.context_parameters.iter().map(|p| p.ty)));
    }
    let mut receivers = Vec::new();
    receivers.extend(dispatch);
    receivers.extend(extension_receiver);
    receivers.extend(context_receivers.iter().map(|p| p.0));
    for receiver in receivers {
        if is_restricted(ctx, e.at(receiver).ty()?)? && !owners.iter().any(|owner| same_receiver(e.at(receiver), *owner)) {
            return Some(false);
        }
    }
    let owner = match restricted_owners.as_slice() {
        [] => return Some(true),
        [owner] => *owner,
        _ => return Some(false),
    };
    if dispatch.is_some_and(|r| same_receiver(e.at(r), owner)) { return Some(true); }
    if let (Some(receiver), Some(ty)) = (extension_receiver, extension_type) {
        if same_receiver(e.at(receiver), owner) && is_restricted(ctx, ty)? { return Some(true); }
    }
    for (receiver, ty) in context_receivers {
        if same_receiver(e.at(receiver), owner) && is_restricted(ctx, ty)? { return Some(true); }
    }
    Some(false)
}
