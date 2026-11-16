//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/{FirMemberFunctionsChecker,FirNonMemberFunctionsChecker,
//! FirInfixFunctionDeclarationChecker,FirFunctionParameterChecker,FirFunctionNameChecker}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. `checkParameterNameChangedOnOverride` of
//! FirFunctionParameterChecker is [`super::overrides::parameter_name_changed_on_override_checker`].
//! `isCompanionExtension` (companion blocks, experimental) is not modelled: an extension is never
//! a companion extension. The JVM has no `platformDiagnosticSuppressor`.

use ktrs_sema::hir::{ClassKind, Code, DeclId, DeclKind, DiagnosticKind, ExprId, ExprKind, Modality, Modifiers, Reference, ResolvedSymbol, Source, TypeRefKind, Visibility};
use ktrs_sema::name::known;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, ClassSymbol};
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_syntax::{NodeId, SyntaxKind as K};

use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::{fully_expanded, is_inside_class_with};
use crate::checkers::renderers::render_type;
use crate::checkers::symbol_renderer::{callable_status, declaration_name};

/// `FirRegularClassSymbol.canHaveAbstractDeclaration`.
fn can_have_abstract_declaration(ctx: &CheckerContext<'_>, class: ClassSymbol, kind: ClassKind) -> bool {
    kind == ClassKind::Interface || kind == ClassKind::EnumClass || matches!(ctx.r.modality(class), Modality::Abstract | Modality::Sealed)
}

/// `FirMemberFunctionsChecker`.
pub fn member_functions_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Function(function) = &d.decl.kind else { return };
    // `containingDeclarations.lastIsInstanceOrNull<FirClassSymbol<*>>()`: also the class around a
    // local function of a member.
    let Some(containing) = ctx.containing_class() else { return };
    let Some(Sym::Class(class)) = containing.symbol else { return };
    let class_kind = match &containing.decl.kind {
        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => k.class_kind,
        _ => return,
    };
    let is_regular_class = matches!(containing.decl.kind, DeclKind::Class(_));
    if !d.decl.source.is_real() {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    let status = callable_status(ctx.r, symbol);
    // The modifier list is the source of truth when conflicting modality modifiers are written.
    let has_abstract_modifier = d.decl.modifiers.has(Modifiers::ABSTRACT);
    let is_abstract = status.modality == Modality::Abstract || has_abstract_modifier;
    let has_body = function.body.is_some();
    let function_name = declaration_name(Sym::Callable(symbol));
    if is_abstract {
        if is_regular_class && !can_have_abstract_declaration(ctx, class, class_kind) {
            reporter.report(d.decl.source, "ABSTRACT_FUNCTION_IN_NON_ABSTRACT_CLASS", vec![function_name.clone(), declaration_name(Sym::Class(class))]);
        }
        if has_body {
            reporter.report(d.decl.source, "ABSTRACT_FUNCTION_WITH_BODY", vec![function_name.clone()]);
        }
    }
    // `isInsideExpectClass` / `isInsideExternalClass`: the containing class is on the context's
    // stack.
    let is_inside_expect_class = is_inside_class_with(ctx, sf::EXPECT);
    let is_inside_external = is_inside_class_with(ctx, sf::EXTERNAL);
    if !has_body {
        if class_kind == ClassKind::Interface {
            if matches!(crate::visibility::callable_visibility(ctx.r, symbol), Visibility::Private | Visibility::PrivateToThis) {
                reporter.report(d.decl.source, "PRIVATE_FUNCTION_WITH_NO_BODY", vec![function_name]);
            }
            // `shouldReportOpenInInterface`
            if d.decl.modifiers.has(Modifiers::OPEN) && !has_abstract_modifier && status.modality == Modality::Abstract && !is_inside_expect_class {
                reporter.report(d.decl.source, "REDUNDANT_OPEN_IN_INTERFACE", vec![]);
            }
        } else if !is_inside_expect_class && !has_abstract_modifier && !status.has(sf::EXTERNAL) && !is_inside_external {
            reporter.report(d.decl.source, "NON_ABSTRACT_FUNCTION_WITH_NO_BODY", vec![function_name]);
        }
    }
}

/// `FirFunctionNameChecker`: a non-local function without a name (the parser makes a function
/// of a block at top level, as after `fun f() -> T` or `function f() {}`).
pub fn function_name_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Function(_)) || !d.decl.source.is_real() || d.decl.name != known::NO_NAME_PROVIDED {
        return;
    }
    // `containingDeclarations.lastOrNull() is FirFileSymbol || ... is FirClassSymbol<*>`.
    let is_non_local = ctx.containing_declarations.last().is_none_or(|c| matches!(c.symbol, Some(Sym::Class(_))));
    if is_non_local {
        reporter.report(d.decl.source, "FUNCTION_DECLARATION_WITH_NO_NAME", vec![]);
    }
}

/// `FirNonMemberFunctionsChecker`.
pub fn non_member_functions_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // `containingClassLookupTag() != null || declaration is FirPropertyAccessor`: constructors
    // and members are skipped.
    let has_body = match &d.decl.kind {
        DeclKind::Function(f) => f.body.is_some(),
        DeclKind::AnonymousFunction(f) => f.body.is_some(),
        _ => return,
    };
    let Some(symbol) = d.callable() else { return };
    if symbol.data().dispatch_class.is_some() {
        return;
    }
    if !d.decl.source.is_real() || d.decl.modifiers.has(Modifiers::ABSTRACT) {
        return;
    }
    let status = callable_status(ctx.r, symbol);
    if status.has(sf::EXTERNAL) {
        return;
    }
    if !has_body && !status.has(sf::EXPECT) {
        reporter.report(d.decl.source, "NON_MEMBER_FUNCTION_NO_BODY", vec![declaration_name(Sym::Callable(symbol))]);
    }
}

/// `FirInfixFunctionDeclarationChecker`.
pub fn infix_function_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // Constructors and accessors cannot be `infix`; the status of an anonymous function is its
    // modifier list.
    let Some(symbol) = d.callable() else { return };
    let (value_parameters, has_receiver, is_infix) = match &d.decl.kind {
        DeclKind::Function(f) => (&f.value_parameters, f.receiver.is_some(), callable_status(ctx.r, symbol).has(sf::INFIX)),
        DeclKind::AnonymousFunction(f) => (&f.value_parameters, f.receiver.is_some(), d.decl.modifiers.has(Modifiers::INFIX)),
        _ => return,
    };
    if !is_infix {
        return;
    }
    // `hasExtensionOrDispatchReceiver`
    let has_extension_or_dispatch_receiver = has_receiver || symbol.data().dispatch_class.is_some();
    let single_is_vararg = || matches!(&d.arena.decl(value_parameters[0]).kind, DeclKind::ValueParameter(p) if p.is_vararg);
    if value_parameters.len() != 1 || !has_extension_or_dispatch_receiver || single_is_vararg() {
        reporter.report(d.decl.source, "INAPPLICABLE_INFIX_MODIFIER", vec![]);
    }
}

/// The parts of a `FirFunction` the parameter checks read.
struct Function<'a> {
    value_parameters: &'a [DeclId],
    context_parameters: &'a [DeclId],
    is_anonymous: bool,
    is_constructor: bool,
    is_primary_constructor: bool,
}

fn function_of<'a>(d: &DeclNode<'a>) -> Option<Function<'a>> {
    let function = |value_parameters, context_parameters, is_anonymous, is_constructor, is_primary_constructor| Function { value_parameters, context_parameters, is_anonymous, is_constructor, is_primary_constructor };
    Some(match &d.decl.kind {
        DeclKind::Function(f) => function(&f.value_parameters, &f.context_parameters, false, false, false),
        DeclKind::Constructor(c) => function(&c.value_parameters, &c.context_parameters, false, true, c.is_primary),
        DeclKind::PropertyAccessor(a) => function(&a.value_parameters, &[], false, false, false),
        DeclKind::AnonymousFunction(f) => function(&f.value_parameters, &f.context_parameters, true, false, false),
        _ => return None,
    })
}

/// `FirFunctionParameterChecker` (without `checkParameterNameChangedOnOverride`).
pub fn function_parameter_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(function) = function_of(d) else { return };
    check_vararg_parameters(ctx, d, &function, reporter);
    check_parameter_types(d, &function, reporter);
    check_uninitialized_parameter(ctx, d, &function, reporter);
    check_val_or_var_parameter(ctx, d, &function, reporter);
}

/// `checkParameterTypes`: a parameter without a type where one is required. Upstream leaves the
/// error type refs with a real source to the error-node collector, which ktrs does not run over
/// declaration headers; this checker reports them all.
fn check_parameter_types(d: &DeclNode<'_>, function: &Function<'_>, reporter: &mut Reporter<'_>) {
    if function.is_anonymous {
        return;
    }
    for &p in function.value_parameters.iter().chain(function.context_parameters) {
        let parameter = d.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &parameter.kind else { continue };
        // `toFirDiagnostics`: nothing for a parameter without a name (KT-75831).
        if parameter.name == ktrs_sema::name::known::NO_NAME_PROVIDED {
            continue;
        }
        if let TypeRefKind::Error { diagnostic, .. } = &d.arena.type_ref(vp.type_ref).kind {
            if diagnostic.kind == DiagnosticKind::ValueParameterWithNoTypeAnnotation {
                reporter.report(parameter.source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE", vec![]);
            }
        }
    }
}

/// `checkVarargParameters`.
fn check_vararg_parameters(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, function: &Function<'_>, reporter: &mut Reporter<'_>) {
    let varargs: Vec<(usize, DeclId)> = function
        .value_parameters
        .iter()
        .enumerate()
        .filter(|(_, &p)| matches!(&d.arena.decl(p).kind, DeclKind::ValueParameter(vp) if vp.is_vararg))
        .map(|(i, &p)| (i, p))
        .collect();
    if varargs.len() > 1 {
        for &(_, p) in &varargs {
            reporter.report(d.arena.decl(p).source, "MULTIPLE_VARARG_PARAMETERS", vec![]);
        }
    }
    let signature = d.callable().and_then(|s| s.data().signature.get());
    for &(index, p) in &varargs {
        // The element type (`arrayElementType()`; the parameter type of an anonymous function).
        let Some(parameter) = signature.and_then(|s| s.value_parameters.get(index)) else { continue };
        let element = parameter.vararg_element.unwrap_or(parameter.ty);
        if element.is_error() {
            continue;
        }
        let element = fully_expanded(ctx, element);
        if is_nothing_or_nullable_nothing(fully_expanded(ctx, least_upper_bound(ctx, element))) || is_inline_class(ctx, element) && !is_unsigned_type(element) {
            reporter.report(d.arena.decl(p).source, "FORBIDDEN_VARARG_PARAMETER_TYPE", vec![render_type(element)]);
        }
    }
}

/// `ConeKotlinType.leastUpperBound`: the intersection of the class-like upper bounds.
fn least_upper_bound(ctx: &CheckerContext<'_>, t: TypeId) -> TypeId {
    let bounds = crate::checkers::type_compat::collect_upper_bounds(ctx, t);
    if bounds.is_empty() {
        return standard_types().nullable_any;
    }
    ctx.with_types(|c| c.intersect_types(&bounds))
}

fn is_nothing_or_nullable_nothing(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. }) && t.class_id() == Some(standard_class_ids().nothing)
}

/// `ConeKotlinType.isInlineClass`: the type constructor is a value class.
fn is_inline_class(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let TypeKind::Class { .. } = t.kind() else { return false };
    let Some(class) = t.class_id().and_then(|c| ctx.r.class_like(ctx.session, c)) else { return false };
    ctx.r.class_status(class).has(sf::VALUE_CLASS)
}

/// `isUnsignedTypeOrNullableUnsignedType`.
fn is_unsigned_type(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { .. }) && t.class_id().is_some_and(|c| standard_class_ids().is_unsigned_type(c))
}

/// `checkUninitializedParameter`: a default value that reads its own parameter or a later one.
fn check_uninitialized_parameter(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, function: &Function<'_>, reporter: &mut Reporter<'_>) {
    let signature = d.callable().and_then(|s| s.data().signature.get());
    let parameter_symbols: Vec<Option<CallableSymbol>> = function
        .value_parameters
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            signature.and_then(|s| s.value_parameters.get(i)).and_then(|v| v.symbol).or_else(|| match ctx.symbol_of(d.arena, p) {
                Some(Sym::Callable(c)) => Some(c),
                _ => None,
            })
        })
        .collect();
    for (index, &p) in function.value_parameters.iter().enumerate() {
        let DeclKind::ValueParameter(vp) = &d.arena.decl(p).kind else { continue };
        let Some(default) = vp.default_value else { continue };
        let Some((body, root)) = default_value_root(ctx, d.arena, default) else { continue };
        // The receiver of an implicit invoke `f()` is created by resolution with the source of
        // the call; its name `f` is the source of the call's callee reference.
        let mut invoke_receiver_names: Vec<(ExprId, Source)> = Vec::new();
        crate::body::model::walk(body, root, &mut |e| {
            let expr = body.expr(e);
            if let ExprKind::Call { is_implicit_invoke: true, callee, explicit_receiver, resolved, .. } = &expr.kind {
                let receiver = resolved.as_ref().and_then(|r| r.dispatch_receiver).or(*explicit_receiver);
                let name = match callee {
                    Reference::ResolvedNamed { source, .. } | Reference::Named { source, .. } => *source,
                    Reference::ResolvedError(r) => r.source,
                    _ => Source::NONE,
                };
                if let Some(receiver) = receiver.filter(|_| !name.node.is_none()) {
                    invoke_receiver_names.push((receiver, name.real_element()));
                }
            }
            // `visitQualifiedAccessExpression` (function calls and callable references are
            // qualified accesses too); `toResolvedValueParameterSymbol()`.
            let callee = match &expr.kind {
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => callee,
                _ => return,
            };
            let referred = match callee {
                Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
                Reference::ResolvedError(r) => match r.symbol.callable() {
                    Some(c) => c,
                    None => return,
                },
                _ => return,
            };
            // Parameters of other functions are not checked.
            let Some(referred_index) = parameter_symbols.iter().position(|s| *s == Some(referred)) else { return };
            if index <= referred_index {
                let source = invoke_receiver_names.iter().find(|(r, _)| *r == e).map_or(expr.source, |(_, name)| *name);
                reporter.report(source, "UNINITIALIZED_PARAMETER", vec![referred.name().as_str().to_string()]);
            }
        });
    }
}

/// The resolved arena and root of a default value.
fn default_value_root<'a>(ctx: &CheckerContext<'a>, arena: Arena<'a>, code: Code) -> Option<(&'a ktrs_sema::hir::Body, ExprId)> {
    match arena {
        Arena::File(_) => ctx.bodies.resolved(code.body),
        Arena::Body(_, body) => Some((body, code.root)),
    }
}

/// `checkValOrVarParameter`: `val`/`var` is valid on the parameters of a primary constructor only.
fn check_val_or_var_parameter(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, function: &Function<'_>, reporter: &mut Reporter<'_>) {
    if function.is_primary_constructor {
        return;
    }
    for &p in function.value_parameters {
        let source = d.arena.decl(p).source;
        if !source.is_real() || source.node.is_none() {
            continue;
        }
        let keyword = ctx.tree.children(NodeId(source.node.0)).find_map(|n| match ctx.tree.kind(n) {
            K::VAL_KEYWORD => Some("val"),
            K::VAR_KEYWORD => Some("var"),
            _ => None,
        });
        let Some(keyword) = keyword else { continue };
        let factory = if function.is_constructor { "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER" } else { "VAL_OR_VAR_ON_FUN_PARAMETER" };
        reporter.report(source, factory, vec![keyword.to_string()]);
    }
}
