//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirReassignmentAndInvisibleSetterChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Business concept: an assignment is only legal to a variable that may still be written.
//! This checker decides everything that needs no control flow: value parameters, enum entries,
//! `val`s that are initialized where they are declared, `val`s of other objects, invisible
//! setters, and left-hand sides that are no variable at all. The first assignment of a `val`
//! without initializer is legal, so those are left to the control-flow analysis
//! (`crate::body::cfa`): locals, top-level properties inside the file's initialization graph
//! and members inside their owner's initialization.
//!
//! Differences from upstream:
//! - `isInFileGraph` walks the containing declarations instead of the graphs (the graphs are
//!   not kept after body resolution); the nesting rules are those of `ControlFlowGraphBuilder`.
//! - `isConflictingError` does not look at the candidates of an erroneous reference: an
//!   erroneous left-hand side never reports VARIABLE_EXPECTED here (its resolution error is
//!   reported).
//! - INVISIBLE_SETTER does not check the dispatch receiver ([`is_setter_visible`]): a setter
//!   that its class makes visible for some receiver is taken to be visible.
//! - A substitution override that only changes the dispatch receiver type stands for its
//!   original (`crate::body::cfa::unwrap_receiver_only_substitution_override`).

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol, ThisOwner, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, Origin};

use crate::checkers::context::{Arena, CheckerContext, Containing, ExprNode, Reporter, Sym};
use crate::checkers::helpers::unwrap_smartcast;
use crate::checkers::symbol_renderer::{callable_status, name_of_declaration_or_file};
use crate::member_scopes::unwrap_fake_overrides;

/// `FirReassignmentAndInvisibleSetterChecker`.
pub fn reassignment_and_invisible_setter_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Assignment { lvalue, .. } = &e.expr.kind else { return };
    let lvalue = e.at(*lvalue);
    let access = unwrap_lvalue(lvalue);
    let reference = lvalue_reference(lvalue);
    check_invisible_setter(ctx, lvalue, reference, reporter);
    check_val_reassignment_via_backing_field(ctx, lvalue, reference, reporter);
    check_val_reassignment_on_value_parameter_or_enum_entry(lvalue, reference, reporter);
    check_variable_expected(lvalue, access, reference, reporter);
    check_val_reassignment(ctx, lvalue, access, reference, reporter);
}

/// `FirVariableAssignment.unwrapLValue()`: the `FirQualifiedAccessExpression` assigned to.
pub(crate) fn unwrap_lvalue<'a>(lvalue: ExprNode<'a>) -> Option<ExprNode<'a>> {
    let inner = match &lvalue.expr.kind {
        ExprKind::DesugaredAssignmentValueReference { expression } => lvalue.at(*expression),
        _ => lvalue,
    };
    matches!(inner.expr.kind, ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } | ExprKind::ComponentCall { .. } | ExprKind::CallableReference { .. }).then_some(inner)
}

/// `FirVariableAssignment.calleeReference` (`toReferenceImpl` of the left-hand side).
pub(crate) fn lvalue_reference<'a>(lvalue: ExprNode<'a>) -> Option<&'a Reference> {
    match &lvalue.expr.kind {
        ExprKind::SmartCast { original, .. } => lvalue_reference(lvalue.at(*original)),
        ExprKind::DesugaredAssignmentValueReference { expression } => lvalue_reference(lvalue.at(*expression)),
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
        _ => None,
    }
}

/// `FirReference.toResolvedCallableSymbol()` (error references with a symbol included).
pub(crate) fn resolved_callable_of(reference: Option<&Reference>) -> Option<CallableSymbol> {
    let symbol = match reference? {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        Reference::ResolvedError(e) => e.symbol.callable()?,
        _ => return None,
    };
    Some(crate::body::cfa::unwrap_receiver_only_substitution_override(symbol))
}

/// What a `FirVariableSymbol` is, as far as assignments are concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VariableKind {
    /// `FirRegularPropertySymbol` (member or top-level) and `FirLocalPropertySymbol`.
    Property { is_local: bool },
    /// `FirSyntheticPropertySymbol`.
    SyntheticProperty,
    /// `FirFieldSymbol` (Java fields).
    Field,
    /// `FirBackingFieldSymbol` (`field`).
    BackingField,
    /// `FirDelegateFieldSymbol`.
    DelegateField,
    ValueParameter,
    EnumEntry,
}

/// The declaration of a source or local callable, in the file being checked.
pub(crate) fn declaration_of<'a>(ctx: &CheckerContext<'a>, c: CallableSymbol) -> Option<(Arena<'a>, &'a ktrs_sema::hir::Decl)> {
    match c.data().origin {
        Origin::Source { file, decl, .. } if file == ctx.file.id => Some((Arena::File(ctx.file), ctx.file.decl(decl))),
        Origin::Local { file, body, decl, .. } if file == ctx.file.id => {
            let (arena, _) = ctx.bodies.resolved(body)?;
            Some((Arena::Body(body, arena), arena.decl(decl)))
        }
        _ => None,
    }
}

/// `FirReference.toResolvedVariableSymbol()` with its kind; `None` for functions, classes and
/// unresolved references.
pub(crate) fn variable_kind(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<VariableKind> {
    Some(match c.kind() {
        CallableKind::Property => VariableKind::Property { is_local: false },
        CallableKind::LocalVariable => VariableKind::Property { is_local: true },
        CallableKind::SyntheticProperty => VariableKind::SyntheticProperty,
        CallableKind::ValueParameter => VariableKind::ValueParameter,
        CallableKind::EnumEntry => VariableKind::EnumEntry,
        CallableKind::Field => match c.data().origin {
            Origin::Source { file, decl, .. } => match ctx.r.hir_file(file).decl(decl).kind {
                DeclKind::BackingField { .. } => VariableKind::BackingField,
                _ => VariableKind::DelegateField,
            },
            Origin::Local { .. } => match declaration_of(ctx, c).map(|(_, d)| &d.kind) {
                Some(DeclKind::BackingField { .. }) => VariableKind::BackingField,
                _ => VariableKind::DelegateField,
            },
            _ => VariableKind::Field,
        },
        CallableKind::Function | CallableKind::PropertyAccessor | CallableKind::Constructor | CallableKind::AnonymousFunction => return None,
    })
}

/// The resolved status of a variable, or the declared one of a source declaration that the
/// STATUS phase does not visit (value parameters).
fn variable_status(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<ktrs_sema::symbols::Status> {
    match (c.data().status.get(), c.data().origin) {
        (Some(status), _) => Some(*status),
        (None, Origin::Source { .. }) => Some(callable_status(ctx.r, c)),
        (None, _) => None,
    }
}

/// `FirVariableSymbol.isVar`.
fn is_var(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    match c.kind() {
        CallableKind::SyntheticProperty => c.data().accessors.get().is_some_and(|a| a.setter.is_some()),
        _ => variable_status(ctx, c).is_some_and(|s| s.has(sf::IS_VAR)),
    }
}

/// `checkInvisibleSetter`.
fn check_invisible_setter(ctx: &CheckerContext<'_>, lvalue: ExprNode<'_>, reference: Option<&Reference>, reporter: &mut Reporter<'_>) {
    // `calleeReference.isVisibilityError`: the invisible property itself is reported.
    if matches!(reference, Some(Reference::ResolvedError(_))) {
        return;
    }
    let Some(property) = resolved_callable_of(reference) else { return };
    if !matches!(property.kind(), CallableKind::Property) {
        return;
    }
    let Some(setter) = unwrap_fake_overrides(property).data().accessors.get().and_then(|a| a.setter) else { return };
    if is_setter_visible(ctx, setter) {
        return;
    }
    let visibility = match crate::visibility::callable_visibility(ctx.r, setter) {
        Visibility::Unknown | Visibility::Local => return,
        v => crate::checkers::renderers::visibility(v),
    };
    reporter.report(
        lvalue.expr.source,
        "INVISIBLE_SETTER",
        vec![property.name().as_str().to_string(), visibility.to_string(), name_of_declaration_or_file(property.data().id.class)],
    );
}

/// `FirVisibilityChecker.isVisible(setterSymbol, ...)` without the checks of the dispatch
/// receiver (a `private` or `protected` setter is taken to be visible wherever its class makes
/// it visible for some receiver: no diagnostic rather than a false one).
fn is_setter_visible(ctx: &CheckerContext<'_>, setter: CallableSymbol) -> bool {
    use ktrs_sema::name::ClassId;
    let containing: Vec<ClassId> = ctx.containing_declarations.iter().filter_map(|c| match c.symbol { Some(Sym::Class(k)) => Some(k.class_id()), _ => None }).collect();
    // `ownerIfCompanion`: the members of a companion are as visible as those of its class.
    let owner_if_companion = |class: ClassId| -> ClassId {
        match (class.outer(), ctx.r.class_like(ctx.session, class)) {
            (Some(outer), Some(symbol)) if !class.is_local() && ctx.r.is_companion(symbol) => outer,
            _ => class,
        }
    };
    let can_see_private = |owner: ClassId| containing.contains(&owner_if_companion(owner));
    match crate::visibility::callable_visibility(ctx.r, setter) {
        Visibility::Public | Visibility::Unknown | Visibility::Local => true,
        // `internal`: the same module or a friend module (also one given as binaries).
        Visibility::Internal => match setter.data().origin {
            Origin::Library { root } | Origin::Java { root } => ctx.r.session(ctx.session).providers.friend_roots.contains(&root),
            origin => origin.session().is_some_and(|s| s == ctx.session || ctx.r.session(ctx.session).friends.contains(&s)),
        },
        Visibility::Private | Visibility::PrivateToThis => match setter.data().dispatch_class {
            Some(owner) => can_see_private(owner),
            None => matches!(setter.data().origin, Origin::Source { file, .. } if file == ctx.file.id),
        },
        Visibility::Protected | Visibility::ProtectedAndPackage | Visibility::PackagePrivate => match setter.data().dispatch_class {
            Some(owner) => {
                let star = |id: ClassId| {
                    let n = ctx.r.class_like(ctx.session, id).map_or(0, |s| s.data().type_parameters.len());
                    ktrs_sema::types::TypeId::class(id, std::iter::repeat_n(ktrs_sema::types::Projection::Star, n).collect::<smallvec::SmallVec<_>>(), false)
                };
                let is_subclass_of = |class: ClassId, of: ClassId| class == of || crate::checkers::helpers::is_subtype_of(ctx, star(class), star(of));
                can_see_private(owner) || containing.iter().any(|c| is_subclass_of(*c, owner) || is_subclass_of(*c, owner_if_companion(owner)))
            }
            None => true,
        },
    }
}

/// `checkValReassignmentViaBackingField`: `field = ...` in the getter of a `val`.
fn check_val_reassignment_via_backing_field(ctx: &CheckerContext<'_>, lvalue: ExprNode<'_>, reference: Option<&Reference>, reporter: &mut Reporter<'_>) {
    let Some(Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(field), source, .. }) = reference else { return };
    if variable_kind(ctx, *field) != Some(VariableKind::BackingField) {
        return;
    }
    // `findClosest<FirPropertyAccessorSymbol> { it.isGetter }` and its property.
    let stack = &ctx.containing_declarations;
    let Some(getter_at) = stack.iter().rposition(|c| matches!(&c.decl.kind, DeclKind::PropertyAccessor(a) if a.is_getter)) else { return };
    let Some(property) = getter_at.checked_sub(1).map(|i| &stack[i]) else { return };
    let DeclKind::Property(p) = &property.decl.kind else { return };
    if p.is_var {
        return;
    }
    // `propertySymbol.getterSymbol != closestGetter`: the field of another property.
    let Some(Sym::Callable(property_symbol)) = property.symbol else { return };
    if property_symbol.data().accessors.get().and_then(|a| a.backing_field) != Some(*field) {
        return;
    }
    let source = if source.node.is_none() { lvalue.expr.source } else { *source };
    reporter.report(source, "VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR", vec![property_symbol.name().as_str().to_string()]);
}

/// `checkValReassignmentOnValueParameterOrEnumEntry`.
fn check_val_reassignment_on_value_parameter_or_enum_entry(lvalue: ExprNode<'_>, reference: Option<&Reference>, reporter: &mut Reporter<'_>) {
    let Some(variable) = resolved_callable_of(reference) else { return };
    if matches!(variable.kind(), CallableKind::ValueParameter | CallableKind::EnumEntry) {
        reporter.report(lvalue.expr.source, "VAL_REASSIGNMENT", vec![variable.name().as_str().to_string()]);
    }
}

/// `checkVariableExpected`.
fn check_variable_expected(lvalue: ExprNode<'_>, access: Option<ExprNode<'_>>, reference: Option<&Reference>, reporter: &mut Reporter<'_>) {
    // `FirPropertyAccessExpression`: a qualified access that is neither `this` nor `super`.
    let is_property_access = access.is_some_and(|a| {
        matches!(&a.expr.kind, ExprKind::QualifiedAccess { callee, .. } if !matches!(callee, Reference::This { .. } | Reference::BoundThis(_) | Reference::ImplicitThis(_) | Reference::Super { .. }))
    });
    if is_property_access {
        // An erroneous reference is reported by its own diagnostic (see the module comment).
        let is_error = matches!(reference, Some(Reference::Error { .. } | Reference::ConeError { .. } | Reference::ResolvedError(_)) | None);
        let is_variable = resolved_callable_of(reference).is_some_and(|c| !matches!(c.kind(), CallableKind::Function | CallableKind::PropertyAccessor | CallableKind::Constructor | CallableKind::AnonymousFunction));
        if is_error || is_variable {
            return;
        }
    }
    reporter.report(lvalue.expr.source, "VARIABLE_EXPECTED", Vec::new());
}

/// `checkValReassignment`.
fn check_val_reassignment(ctx: &CheckerContext<'_>, lvalue: ExprNode<'_>, access: Option<ExprNode<'_>>, reference: Option<&Reference>, reporter: &mut Reporter<'_>) {
    let Some(variable) = resolved_callable_of(reference) else { return };
    let Some(kind) = variable_kind(ctx, variable) else { return };
    // Without a status nothing is known about the variable: do not report.
    let Some(status) = variable_status(ctx, variable) else { return };
    if is_var(ctx, variable) || status.has(sf::LATEINIT) {
        return;
    }
    match kind {
        VariableKind::Property { is_local } => {
            // Assignments of uninitialized `val`s are checked with the control flow graph: the
            // first one is legal.
            if (is_local || is_in_file_graph(ctx, variable)) && requires_initialization(ctx, variable, false) {
                return;
            }
            if requires_initialization(ctx, variable, true) && is_in_owners_initializer(ctx, access, variable) {
                return;
            }
        }
        VariableKind::SyntheticProperty | VariableKind::Field => {}
        // Reported by the other checks of this checker, or not assignable at all.
        VariableKind::BackingField | VariableKind::DelegateField | VariableKind::ValueParameter | VariableKind::EnumEntry => return,
    }
    reporter.report(lvalue.expr.source, "VAL_REASSIGNMENT", vec![variable.name().as_str().to_string()]);
}

/// `FirVariableSymbol.requiresInitialization(isForInitialization)` for a property.
///
/// `for_initialization`: the question is asked inside the initialization of the property's
/// owner, where an initializer further down has not run yet.
pub(crate) fn requires_initialization(ctx: &CheckerContext<'_>, property: CallableSymbol, for_initialization: bool) -> bool {
    if property.kind() == CallableKind::SyntheticProperty {
        return false;
    }
    // A property of another file or module is never inside the graphs analyzed here.
    let Some((arena, decl)) = declaration_of(ctx, property) else { return false };
    let DeclKind::Property(p) = &decl.kind else { return false };
    let Some(status) = variable_status(ctx, property) else { return false };
    let has_backing_field = crate::checkers::helpers::has_backing_field(ctx, arena, p, property, &status);
    if for_initialization {
        return p.delegate.is_some() || has_backing_field;
    }
    let explicit_field_initializer = p.backing_field.is_some_and(|b| matches!(arena.decl(b).kind, DeclKind::BackingField { initializer: Some(_), .. }));
    has_backing_field && p.initializer.is_none() && !explicit_field_initializer && !p.is_catch_parameter
}

/// `FirBasedSymbol.evaluatedInPlace` of a containing declaration.
pub(crate) fn evaluated_in_place(c: &Containing<'_>) -> bool {
    match &c.decl.kind {
        DeclKind::AnonymousFunction(f) => f.resolved.as_ref().is_some_and(|r| r.invocation_kind.is_some()),
        DeclKind::AnonymousObject(_) | DeclKind::Constructor(_) => true,
        DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) => false,
        // Property initializers, `init` blocks, ...
        _ => true,
    }
}

/// `isInFileGraph`: the assignment is evaluated while the file's top-level properties are
/// initialized, and `property` is one of them.
fn is_in_file_graph(ctx: &CheckerContext<'_>, property: CallableSymbol) -> bool {
    let top_level_of_this_file = property.data().dispatch_class.is_none() && matches!(property.data().origin, Origin::Source { file, .. } if file == ctx.file.id);
    if !top_level_of_this_file {
        return false;
    }
    let stack = &ctx.containing_declarations;
    let Some(top_level) = stack.first() else { return true };
    // `isUsedInControlFlowGraphBuilderForFile`: the file graph is built out of its properties.
    if !matches!(top_level.decl.kind, DeclKind::Property(_)) {
        return false;
    }
    // Every further declaration must be a subgraph of the one before it.
    stack.windows(2).all(|w| is_sub_graph_of(&w[0], &w[1]))
}

/// Whether the graph of `inner` is a subgraph of a node of the graph of `outer`
/// (`ControlFlowGraphBuilder`): local functions, lambdas, local classes and anonymous objects
/// are subgraphs of the body they are declared in; the members of a local class of its class
/// graph. Accessors are not part of their property's initializer graph, and declarations
/// without code have no graph.
fn is_sub_graph_of(outer: &Containing<'_>, inner: &Containing<'_>) -> bool {
    match &inner.decl.kind {
        DeclKind::AnonymousFunction(_) | DeclKind::AnonymousObject(_) => true,
        DeclKind::Function(_) | DeclKind::Class(_) => true,
        DeclKind::Constructor(_) | DeclKind::AnonymousInitializer { .. } => matches!(outer.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)),
        DeclKind::Property(p) => p.initializer.is_some() || p.delegate.is_some(),
        DeclKind::ValueParameter(p) => p.default_value.is_some(),
        _ => false,
    }
}

/// `isInOwnersInitializer`: the assignment `this.property = ...` is evaluated while the
/// owner of `property` is initialized.
fn is_in_owners_initializer(ctx: &CheckerContext<'_>, access: Option<ExprNode<'_>>, property: CallableSymbol) -> bool {
    let Some(access) = access else { return false };
    let ExprKind::QualifiedAccess { resolved: Some(resolved), .. } = &access.expr.kind else { return false };
    let Some(receiver) = resolved.dispatch_receiver else { return false };
    let receiver = unwrap_smartcast(access.at(receiver));
    let ExprKind::QualifiedAccess { callee: Reference::BoundThis(this), .. } = &receiver.expr.kind else { return false };
    let Some(ThisOwner::Class(uninitialized_this)) = this.bound else { return false };
    if property.data().dispatch_class != Some(uninitialized_this.class_id()) {
        return false;
    }
    let stack = &ctx.containing_declarations;
    let Some(index) = stack.iter().position(|c| c.symbol == Some(Sym::Class(uninitialized_this))) else { return false };
    for i in index..stack.len() {
        if !matches!(stack[i].decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)) {
            continue;
        }
        // The parts of a property are evaluated differently: the initializer in place, the
        // accessors later.
        let container = match stack.get(i + 1) {
            Some(next) if matches!(next.decl.kind, DeclKind::Property(_)) => stack.get(i + 2).filter(|a| matches!(a.decl.kind, DeclKind::PropertyAccessor(_))).or(Some(next)),
            next => next,
        };
        // In a member function all outer classes are initialized.
        if container.is_some_and(|c| !evaluated_in_place(c)) {
            return false;
        }
    }
    true
}
