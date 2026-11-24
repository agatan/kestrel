//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {expression/FirDeprecationChecker,type/FirDeprecatedTypeChecker}.kt and of the annotation-based
//! deprecation infos (compiler/fir/providers .../declarations/deprecationUtils.kt,
//! `DeprecationAnnotationInfo`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Deprecations come from `@kotlin.Deprecated`, `@kotlin.DeprecatedSinceKotlin` (against the
//! language version, as the API version) and `@java.lang.Deprecated`. Inheritance of deprecations
//! by overrides, accessor-specific deprecations of Kotlin properties and version requirements are
//! not ported; `@SinceKotlin` (API_NOT_AVAILABLE) is not, as the API version is not modeled.

use ktrs_sema::hir::{Desugaring, ExprKind, Reference, ResolvedSymbol, Source, SrcKind};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{AnnotationValue, CallableKind, CallableSymbol, ClassSymbol, ConstValue};
use ktrs_sema::typesystem::LanguageVersion;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym, TypeRefNode};
use crate::checkers::renderers::optional_sentence;
use crate::checkers::symbol_renderer;

/// `DeprecationLevelValue`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Warning,
    Error,
    Hidden,
}

/// `FirDeprecationInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deprecation {
    pub level: Level,
    /// `getMessage`: the `message` argument (the released compiler does not render
    /// `ReplaceWith`).
    pub message: Option<String>,
}

fn string_arg(a: &AnnotationValue, name: &str) -> Option<String> {
    a.arguments.iter().find(|(n, _)| n.as_str() == name).and_then(|(_, v)| match v {
        ConstValue::String(s) => Some(s.to_string()),
        _ => None,
    })
}

fn parse_version(s: &str) -> Option<LanguageVersion> {
    let mut it = s.split('.');
    Some(LanguageVersion { major: it.next()?.parse().ok()?, minor: it.next()?.parse().ok()? })
}

/// The deprecation declared by a symbol's annotations: the worst of its `@Deprecated`
/// annotations (`computeDeprecationInfoOrNull`: `maxByOrNull { deprecationLevel }`, the first on
/// ties), e.g. a Java member's `@java.lang.Deprecated` (mapped to `kotlin.Deprecated`,
/// "Deprecated in Java") next to its `@kotlin.Deprecated(level = ERROR)`.
pub fn deprecation_of_annotations(annotations: &[AnnotationValue], api: LanguageVersion) -> Option<Deprecation> {
    let ids = standard_class_ids();
    let java_deprecated = ktrs_sema::class_id!("java/lang/Deprecated");
    let deprecated: Vec<&AnnotationValue> = annotations.iter().filter(|a| a.class_id == ids.annotations.deprecated).collect();
    if !deprecated.is_empty() {
        // `deprecatedSinceKotlin = firstOrNull { DeprecatedSinceKotlin }`, for each of them.
        let since = annotations.iter().find(|a| a.class_id == ids.annotations.deprecated_since_kotlin);
        let mut worst: Option<Deprecation> = None;
        for a in deprecated {
            let mut level = match a.arguments.iter().find(|(n, _)| n.as_str() == "level").map(|(_, v)| v) {
                Some(ConstValue::Enum(_, e)) if e.as_str() == "ERROR" => Level::Error,
                Some(ConstValue::Enum(_, e)) if e.as_str() == "HIDDEN" => Level::Hidden,
                _ => Level::Warning,
            };
            // `@DeprecatedSinceKotlin` overrides the level by the API version.
            if let Some(since) = since {
                let reached = |name: &str| string_arg(since, name).and_then(|v| parse_version(&v)).is_some_and(|v| v <= api);
                level = if reached("hiddenSince") {
                    Level::Hidden
                } else if reached("errorSince") {
                    Level::Error
                } else if reached("warningSince") {
                    Level::Warning
                } else {
                    continue;
                };
            }
            if worst.as_ref().is_none_or(|w| level > w.level) {
                worst = Some(Deprecation { level, message: string_arg(a, "message") });
            }
        }
        return worst;
    }
    if annotations.iter().any(|a| a.class_id == java_deprecated) {
        return Some(Deprecation { level: Level::Warning, message: None });
    }
    None
}

pub(crate) fn callable_deprecation(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<Deprecation> {
    let original = crate::member_scopes::original_or_self(c);
    if original.kind() == CallableKind::EnumEntry {
        let origin = original.data().origin;
        if origin.is_java() {
            // Java enum entries have no deprecations provider before 2.4 (`FirJavaFacade`; verified with released 2.3.21/2.4.0).
            if ctx.settings.compiler_before(2, 4) {
                return None;
            }
        } else if origin.session() != Some(ctx.session) {
            // Kotlin enum entries of other compilations are deserialized without a deprecations
            // provider (`ClassDeserialization`): kotlinc sees module dependencies as binaries.
            return None;
        }
    }
    if let Some(local) = local_annotations(ctx, original.data().origin, original.kind() == CallableKind::PropertyAccessor, None) {
        return local_deprecation(ctx, &local);
    }
    let annotations = original.data().annotations.get()?;
    deprecation_of_annotations(annotations, ctx.language().language_version)
}

/// The annotations of a local class or of a member of one, read from its resolved annotation
/// calls: local symbols carry no annotation values (the header evaluator works on file arenas).
/// Upstream computes the deprecations of local classes and their members with the classes
/// (`runAllPhasesForLocalClassLikeDeclarations`); local functions and variables have no
/// deprecations provider and are never reported. `None`: not such a declaration.
/// An accessor also gets the annotations its property targets at it (`@get:`, `@set:`); a
/// property keeps those without an accessor target. Not modeled: `DeprecationLevel.HIDDEN`
/// hiding the member from resolution.
/// `accessor_target`: for a property, only the annotations it targets at that accessor (a
/// default accessor has no declaration of its own).
fn local_annotations(ctx: &CheckerContext<'_>, origin: ktrs_sema::symbols::Origin, is_accessor: bool, accessor_target: Option<ktrs_sema::hir::AnnotationUseSiteTarget>) -> Option<Vec<AnnotationValue>> {
    use ktrs_sema::hir::{AnnotationUseSiteTarget as T, DeclKind};
    let ktrs_sema::symbols::Origin::Local { file, body, decl, .. } = origin else { return None };
    if file != ctx.file_id() {
        return None;
    }
    let (resolved, _) = ctx.bodies.resolved(body)?;
    let arena = crate::checkers::context::Arena::Body(body, resolved);
    let declaration = arena.decl(decl);
    // A member of a local class, or the class itself.
    let is_class = matches!(declaration.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_));
    let class_of = |member: ktrs_sema::hir::DeclId| resolved.decls.iter().any(|d| matches!(&d.kind, DeclKind::Class(c) | DeclKind::AnonymousObject(c) if c.declarations.contains(&member)));
    let property_of_accessor = || resolved.decls.iter().enumerate().find(|(_, d)| matches!(&d.kind, DeclKind::Property(p) if p.getter == Some(decl) || p.setter == Some(decl)));
    let mut out = Vec::new();
    let read = |annotations: &[ktrs_sema::hir::ExprId], accept: &dyn Fn(Option<T>) -> bool, out: &mut Vec<AnnotationValue>| {
        for &a in annotations {
            let ExprKind::AnnotationCall { use_site_target, resolved: call, .. } = &arena.expr(a).kind else { continue };
            if !accept(*use_site_target) {
                continue;
            }
            let Some(class_id) = crate::checkers::declaration::annotation_target::annotation_class(ctx, arena, a).and_then(|t| t.class_id()) else { continue };
            let mut value = AnnotationValue { class_id, arguments: Default::default() };
            for (name, argument) in call.iter().flat_map(|c| c.argument_mapping.iter()) {
                let node = ExprNode::new(arena, *argument);
                let constant = match crate::checkers::evaluator::evaluate_expression(ctx, node) {
                    Some(crate::checkers::evaluator::Evaluation::Evaluated(crate::checkers::evaluator::Value::Literal(Some(v)))) => v,
                    Some(crate::checkers::evaluator::Evaluation::Evaluated(crate::checkers::evaluator::Value::EnumEntry(entry))) => match node.ty().and_then(|t| t.class_id()) {
                        Some(enum_class) => ConstValue::Enum(enum_class, entry),
                        None => continue,
                    },
                    _ => continue,
                };
                value.arguments.push((*name, constant));
            }
            out.push(value);
        }
    };
    if is_accessor {
        let (property_id, property) = property_of_accessor()?;
        if !class_of(ktrs_sema::hir::DeclId::new(property_id as u32)) {
            return None;
        }
        let target = match &property.kind {
            DeclKind::Property(p) if p.getter == Some(decl) => T::PropertyGetter,
            _ => T::PropertySetter,
        };
        read(&declaration.annotations, &|_| true, &mut out);
        read(&property.annotations, &|t| t == Some(target), &mut out);
    } else if is_class {
        read(&declaration.annotations, &|_| true, &mut out);
    } else {
        if !class_of(decl) {
            return None;
        }
        match accessor_target {
            Some(target) => read(&declaration.annotations, &|t| t == Some(target), &mut out),
            None => read(&declaration.annotations, &|t| !matches!(t, Some(T::PropertyGetter | T::PropertySetter | T::Field | T::PropertyDelegateField | T::SetterParameter)), &mut out),
        }
    }
    Some(out)
}

/// The deprecation of [`local_annotations`]. A hidden member is not found by resolution upstream
/// (UNRESOLVED_REFERENCE), which is not modeled for local classes: nothing is reported for it.
fn local_deprecation(ctx: &CheckerContext<'_>, annotations: &[AnnotationValue]) -> Option<Deprecation> {
    deprecation_of_annotations(annotations, ctx.language().language_version).filter(|d| d.level != Level::Hidden)
}

/// `getUseSitesForCallSite`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CallSite {
    /// `FirPropertyAccessExpression`.
    Read,
    /// `FirVariableAssignment`.
    Write,
    Other,
}

/// `getDeprecation(session, callSite)` (`getUseSitesForCallSite` + `forUseSite`). A Java
/// synthetic property is deprecated through its accessors only
/// (`getDeprecationsProviderFromAccessors`): the getter's deprecations apply to reads, the
/// setter's to assignments. A Kotlin property adds its accessors' deprecations
/// (`getDeprecationsAnnotationInfoByUseSiteFromAccessors`: `@Deprecated get`, `@get:Deprecated`)
/// as `PROPERTY_GETTER`/`PROPERTY_SETTER` entries, which take precedence over the property's own
/// deprecation at reads and assignments.
fn use_site_deprecation(ctx: &CheckerContext<'_>, c: CallableSymbol, call_site: CallSite) -> Option<Deprecation> {
    let original = crate::member_scopes::original_or_self(c);
    let accessor_deprecation = || {
        let accessors = original.data().accessors.get()?;
        let accessor = match call_site {
            CallSite::Read => accessors.getter,
            CallSite::Write => accessors.setter,
            CallSite::Other => None,
        }?;
        callable_deprecation(ctx, accessor)
    };
    match original.kind() {
        CallableKind::SyntheticProperty => accessor_deprecation(),
        CallableKind::Property => accessor_deprecation()
            .or_else(|| {
                // `@get:Deprecated` on a member property of a local class.
                let target = match call_site {
                    CallSite::Read => ktrs_sema::hir::AnnotationUseSiteTarget::PropertyGetter,
                    CallSite::Write => ktrs_sema::hir::AnnotationUseSiteTarget::PropertySetter,
                    CallSite::Other => return None,
                };
                local_annotations(ctx, original.data().origin, false, Some(target)).and_then(|a| local_deprecation(ctx, &a))
            })
            .or_else(|| callable_deprecation(ctx, c)),
        _ => callable_deprecation(ctx, c),
    }
}

fn class_deprecation(ctx: &CheckerContext<'_>, c: ClassSymbol) -> Option<Deprecation> {
    if let Some(local) = local_annotations(ctx, c.data().origin, false, None) {
        return local_deprecation(ctx, &local);
    }
    deprecation_of_annotations(c.data().annotations.get()?, ctx.language().language_version)
}

/// `getDeprecationForCallSite` of a class-like symbol: its own deprecation; for a type alias the
/// worst one of the alias and the classes of its expanded type (the first of equal ones).
fn class_like_deprecation(ctx: &CheckerContext<'_>, c: ClassSymbol) -> Option<Deprecation> {
    let mut worst = class_deprecation(ctx, c);
    if c.data().like != ktrs_sema::symbols::ClassLikeKind::TypeAlias {
        return worst;
    }
    let Some(expansion) = ctx.r.alias_expansion(c) else { return worst };
    let expanded = crate::checkers::helpers::fully_expanded(ctx, expansion);
    for_each_type(expanded, &mut |t| {
        let Some(symbol) = t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
        let Some(d) = class_like_deprecation(ctx, symbol) else { return };
        if worst.as_ref().is_none_or(|w| d.level > w.level) {
            worst = Some(d);
        }
    });
    worst
}

/// `ConeKotlinType.forEachType` (type arguments before the type).
fn for_each_type(t: ktrs_sema::types::TypeId, action: &mut dyn FnMut(ktrs_sema::types::TypeId)) {
    use ktrs_sema::types::TypeKind;
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            for_each_type(*lower, action);
            for_each_type(*upper, action);
        }
        TypeKind::DefinitelyNotNull { original } => for_each_type(*original, action),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_type(*x, action)),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|x| for_each_type(x, action)),
        _ => {}
    }
    action(t);
}

/// `isTypealiasExpansionOf` for a type alias: the deprecation `d` comes from its expansion (the
/// alias has none of its own, or a lower one).
fn is_type_alias_expansion_of(ctx: &CheckerContext<'_>, alias: ClassSymbol, d: &Deprecation) -> bool {
    alias.data().like == ktrs_sema::symbols::ClassLikeKind::TypeAlias && class_deprecation(ctx, alias).is_none_or(|own| own.level < d.level)
}

fn report(source: Source, name: &str, d: &Deprecation, reporter: &mut Reporter<'_>) {
    let factory = match d.level {
        Level::Warning => "DEPRECATION",
        Level::Error | Level::Hidden => "DEPRECATION_ERROR",
    };
    reporter.report(source, factory, vec![name.to_string(), optional_sentence(d.message.as_deref().unwrap_or(""))]);
}

/// `reportDeprecation`: TYPEALIAS_EXPANSION_DEPRECATION(_ERROR) (the referenced symbol twice) for a
/// deprecation of a type alias's expansion, DEPRECATION(_ERROR) otherwise.
fn report_api_status(source: Source, name: &str, is_type_alias_expansion: bool, d: &Deprecation, reporter: &mut Reporter<'_>) {
    if !is_type_alias_expansion {
        return report(source, name, d, reporter);
    }
    let factory = match d.level {
        Level::Warning => "TYPEALIAS_EXPANSION_DEPRECATION",
        Level::Error | Level::Hidden => "TYPEALIAS_EXPANSION_DEPRECATION_ERROR",
    };
    // `{2}.` with the plain message (STRING), unlike DEPRECATION's optional sentence.
    reporter.report(source, factory, vec![name.to_string(), name.to_string(), d.message.clone().unwrap_or_default()]);
}

/// A `migrationLF` of `reportDeprecation`: the feature and its issue link.
struct Migration {
    feature: crate::checkers::features::Feature,
    issue: &'static str,
}

/// `reportApiStatusIfNeeded` for a class-like symbol: an error-level deprecation is a
/// DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING while `migration` is disabled.
fn report_class_like(ctx: &CheckerContext<'_>, source: Source, symbol: ClassSymbol, migration: Option<Migration>, reporter: &mut Reporter<'_>) {
    let Some(d) = class_like_deprecation(ctx, symbol) else { return };
    let name = symbol_renderer::class(ctx.r, ctx.session, symbol);
    if let Some(m) = migration.filter(|m| d.level != Level::Warning && !crate::checkers::features::supports(ctx.language(), m.feature)) {
        let since = m.feature.since.expect("a migration feature has a version");
        let feature = format!("This will become an error in language version {}.{}. See https://youtrack.jetbrains.com/issue/{}.", since.major, since.minor, m.issue);
        reporter.report(source, "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING", vec![name, optional_sentence(d.message.as_deref().unwrap_or("")), feature]);
        return;
    }
    let expansion = is_type_alias_expansion_of(ctx, symbol, &d);
    report_api_status(source, &name, expansion, &d, reporter);
}

/// `isExcludedSourceKind`.
fn is_excluded(s: Source) -> bool {
    matches!(s.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction | Desugaring::DataClassCopyFunctionParameter | Desugaring::PropertyFromParameter))
}

/// `isDelegatedPropertySelfAccess`: the generated accessor or delegate call of a delegated
/// property referencing the property itself (`getValue(this, ::p)` in the accessor,
/// `provideDelegate` in the initializer).
fn is_delegated_property_self_access(ctx: &CheckerContext<'_>, s: Source, symbol: CallableSymbol) -> bool {
    if !matches!(s.kind, SrcKind::Desugared(Desugaring::DelegatedPropertyGetter | Desugaring::DelegatedPropertySetter | Desugaring::DelegatedPropertySetterValueParameter | Desugaring::DelegatedPropertyDelegateExpression)) {
        return false;
    }
    ctx.containing_declarations.iter().rev().take(2).any(|c| c.symbol == Some(Sym::Callable(symbol)))
}

/// `FirDeprecationChecker`.
pub fn deprecation_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if is_excluded(e.expr.source) {
        return;
    }
    // `isLhsOfAssignment`.
    if let Some(parent) = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])) {
        if matches!(parent.expr.kind, ExprKind::Assignment { lvalue, .. } if lvalue == e.id) {
            return;
        }
    }
    // `FirVariableAssignment.toReference`: the assigned variable.
    let (target, call_site) = match e.expr.kind {
        // `toReference` sees through smart casts and the desugared lvalue of `x++` / `x += 1`.
        ExprKind::Assignment { lvalue, .. } => {
            let mut lvalue = lvalue;
            loop {
                match e.at(lvalue).expr.kind {
                    ExprKind::SmartCast { original, .. } => lvalue = original,
                    ExprKind::DesugaredAssignmentValueReference { expression } => lvalue = expression,
                    _ => break,
                }
            }
            (e.at(lvalue), CallSite::Write)
        }
        ExprKind::QualifiedAccess { .. } => (*e, CallSite::Read),
        _ => (*e, CallSite::Other),
    };
    let callee = match &target.expr.kind {
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => callee,
        _ => return,
    };
    let (symbol, source) = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. } => (*c, *source),
        _ => return,
    };
    if is_delegated_property_self_access(ctx, e.expr.source, symbol) {
        return;
    }
    let source = if source.node.is_none() { target.expr.source } else { source };
    // `referencedSymbol` rendered by `FirDiagnosticRenderers.SYMBOL` (only for a report: most
    // references are not deprecated).
    let name = || symbol_renderer::callable(ctx.r, ctx.session, symbol);
    if let ExprKind::DelegatedConstructorCall { constructed_type, .. } = e.expr.kind {
        // Only the constructor's own deprecation: the class is FirDeprecatedTypeChecker's.
        if let Some(d) = callable_deprecation(ctx, symbol) {
            let expansion = e.arena.type_ref(constructed_type).ty.is_some_and(|t| crate::checkers::helpers::fully_expanded(ctx, t).attrs().abbreviation.is_some());
            report_api_status(source, &name(), expansion, &d, reporter);
        }
        return;
    }
    // `getWorstDeprecation`: `maxOrNull` of [the class it is called through (a type alias for
    // its constructors), the constructor]; the class comes first, so it wins ties.
    let mut worst = use_site_deprecation(ctx, symbol, call_site);
    let mut through_alias = None;
    if symbol.kind() == CallableKind::Constructor {
        through_alias = crate::calls::typealias_constructors::type_alias_of_constructor(symbol);
        let class = through_alias.or_else(|| symbol.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)));
        if let Some(cd) = class.and_then(|c| class_like_deprecation(ctx, c)) {
            if worst.as_ref().is_none_or(|w| cd.level >= w.level) {
                worst = Some(cd);
            }
        }
    }
    if let Some(d) = worst {
        let expansion = through_alias.is_some_and(|alias| is_type_alias_expansion_of(ctx, alias, &d));
        report_api_status(source, &name(), expansion, &d, reporter);
    }
    report_call_to_deprecated_override_of_hidden(ctx, &target, symbol, source, name, reporter);
}

/// `reportCallToDeprecatedOverrideOfHidden`: calls of overrides of JDK members that Kotlin hides
/// in their declaring class (`ArrayList.getFirst()` of JDK 21, KT-65440).
fn report_call_to_deprecated_override_of_hidden(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, symbol: CallableSymbol, source: Source, name: impl FnOnce() -> String, reporter: &mut Reporter<'_>) {
    let (ExprKind::QualifiedAccess { resolved: Some(a), .. } | ExprKind::Call { resolved: Some(a), .. }) = &e.expr.kind else { return };
    let Some(body) = e.arena.body_id() else { return };
    let flagged = a
        .non_fatal_diagnostics
        .iter()
        .any(|d| matches!(ctx.bodies.cone(body, *d), Some(crate::body::cone::ConeDiagnostic::CallToDeprecatedOverrideOfHidden)));
    if !flagged {
        return;
    }
    // The synthetic property's getter (`delegateFunctionSymbol`) names the replacement.
    let callable_name = match crate::java::synthetic::synthetic_property_accessors(symbol).and_then(|acc| acc.getter) {
        Some(getter) => crate::member_scopes::original_or_self(getter).name(),
        None => symbol.name(),
    };
    let message = match callable_name.as_str() {
        "getFirst" => "This declaration will be renamed in a future version of Kotlin. Please consider using the 'first()' stdlib extension if the collection supports fast random access.",
        "getLast" => "This declaration will be renamed in a future version of Kotlin. Please consider using the 'last()' stdlib extension if the collection supports fast random access.",
        _ => "This declaration is redundant in Kotlin and might be removed soon.",
    };
    reporter.report(source, "DEPRECATION", vec![name(), optional_sentence(message)]);
}

/// `FirDeprecatedQualifierChecker` (the qualifier's classifier).
pub fn deprecated_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    // `isExcludedSourceKind` (generated data class members, properties from parameters,
    // implicit receivers: no source of their own).
    if is_excluded(e.expr.source) || e.expr.source.kind == SrcKind::Implicit || e.expr.source.node.is_none() {
        return;
    }
    let Some(symbol) = q.symbol else { return };
    // `secondToLastContainer is FirImplicitInvokeCall && it.explicitReceiver == expression`
    let invoked = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])).is_some_and(|p| {
        matches!(p.expr.kind, ExprKind::Call { is_implicit_invoke: true, explicit_receiver: Some(r), .. } if r == e.id)
    });
    let migration = invoked.then_some(Migration { feature: crate::checkers::features::ReportDeprecationsOfClassifiersInImplicitInvokes, issue: "KT-82456" });
    report_class_like(ctx, e.expr.source, symbol, migration, reporter);
    // Accessing the companion is the last transition of `TA -> Owner ~> Companion`.
    let Some(companion) = q.accessed_object.filter(|_| q.resolved_to_companion_object) else { return };
    let Some(d) = class_deprecation(ctx, companion) else { return };
    let name = symbol_renderer::class(ctx.r, ctx.session, companion);
    let recently_fixed = e.arena.body_id().is_some_and(|body| {
        q.non_fatal_diagnostics.iter().any(|x| matches!(ctx.bodies.cone(body, *x), Some(crate::body::cone::ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed)))
    });
    let feature = crate::checkers::features::ReportDeprecatedCompanionInDelegation;
    if d.level != Level::Warning && recently_fixed && !crate::checkers::features::supports(ctx.language(), feature) {
        reporter.report(
            e.expr.source,
            "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING",
            vec![name.to_string(), optional_sentence(d.message.as_deref().unwrap_or("")), "This will become an error in language version 2.5. See https://youtrack.jetbrains.com/issue/KTLC-408.".to_string()],
        );
        return;
    }
    report(e.expr.source, &name, &d, reporter);
}

/// `FirDeprecatedTypeChecker`.
pub fn deprecated_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    if !t.type_ref.source.is_real() {
        return;
    }
    let Some(ty) = t.ty else { return };
    let abbreviated = ty.attrs().abbreviation.unwrap_or(ty);
    let Some(symbol) = abbreviated.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    report_class_like(ctx, t.type_ref.source, symbol, None, reporter);
}

/// `FirImportsChecker` deprecation part: the imported class (with `NoDeprecationOnImportStatements`
/// only a nested one, as the use sites report top-level classes) and its outer classes.
pub fn deprecated_import_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let (session, file_idx) = ctx.r.file_loc(ctx.file.id);
    let imports = crate::phases::imports::file_imports(ctx.r, session, file_idx);
    let no_deprecation_on_imports = crate::checkers::features::supports(ctx.language(), crate::checkers::features::NoDeprecationOnImportStatements);
    for import in &imports.imports {
        if !import.source.is_real() || import.imported_fq_name.is_root() {
            continue;
        }
        let parent = import.resolved_parent_class_id();
        let mut class_id = match parent {
            Some(p) => Some(p),
            None => import.imported_fq_name.parent().map(|p| ClassId::top_level(p, import.imported_fq_name.short_name())),
        };
        let mut is_previously_ignored_outer_class = false;
        if parent.is_none() && no_deprecation_on_imports {
            class_id = class_id.and_then(|c| c.outer());
            is_previously_ignored_outer_class = true;
        }
        while let Some(id) = class_id {
            if let Some(symbol) = ctx.r.class_like(ctx.session, id) {
                let migration = is_previously_ignored_outer_class
                    .then_some(Migration { feature: crate::checkers::features::ReportDeprecationsOfOuterImportedClasses, issue: "KTLC-397" });
                report_class_like(ctx, import.source, symbol, migration, reporter);
            }
            class_id = id.outer();
            is_previously_ignored_outer_class = true;
        }
    }
}
