//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {expression/FirDeprecationChecker,type/FirDeprecatedTypeChecker}.kt and of the annotation-based
//! deprecation infos (compiler/fir/providers .../declarations/deprecationUtils.kt,
//! `DeprecationAnnotationInfo`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Deprecations come from `@kotlin.Deprecated`, `@kotlin.DeprecatedSinceKotlin` (against the
//! language version, as the API version) and `@java.lang.Deprecated`. Inheritance of deprecations
//! by overrides, accessor-specific deprecations of Kotlin properties, version requirements and typealias expansion
//! diagnostics are not ported.

use ktrs_sema::hir::{Desugaring, ExprKind, Reference, ResolvedSymbol, Source, SrcKind};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{AnnotationValue, CallableKind, CallableSymbol, ClassSymbol, ConstValue};
use ktrs_sema::typesystem::LanguageVersion;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym, TypeRefNode};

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
    pub message: Option<String>,
    /// `ReplaceWith(expression, imports)`.
    pub replace_with: Option<(String, Vec<String>)>,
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

/// The deprecation declared by a symbol's annotations.
pub fn deprecation_of_annotations(annotations: &[AnnotationValue], api: LanguageVersion) -> Option<Deprecation> {
    let ids = standard_class_ids();
    let java_deprecated = ktrs_sema::class_id!("java/lang/Deprecated");
    let kotlin = annotations.iter().find(|a| a.class_id == ids.annotations.deprecated);
    if let Some(a) = kotlin {
        let mut level = match a.arguments.iter().find(|(n, _)| n.as_str() == "level").map(|(_, v)| v) {
            Some(ConstValue::Enum(_, e)) if e.as_str() == "ERROR" => Level::Error,
            Some(ConstValue::Enum(_, e)) if e.as_str() == "HIDDEN" => Level::Hidden,
            _ => Level::Warning,
        };
        // `@DeprecatedSinceKotlin` overrides the level by the API version.
        if let Some(since) = annotations.iter().find(|a| a.class_id == ids.annotations.deprecated_since_kotlin) {
            let reached = |name: &str| string_arg(since, name).and_then(|v| parse_version(&v)).is_some_and(|v| v <= api);
            level = if reached("hiddenSince") {
                Level::Hidden
            } else if reached("errorSince") {
                Level::Error
            } else if reached("warningSince") {
                Level::Warning
            } else {
                return None;
            };
        }
        let replace_with = a.arguments.iter().find(|(n, _)| n.as_str() == "replaceWith").and_then(|(_, v)| match v {
            ConstValue::Annotation(r) => {
                let expression = string_arg(r, "expression")?;
                let imports = r
                    .arguments
                    .iter()
                    .find(|(n, _)| n.as_str() == "imports")
                    .map(|(_, v)| match v {
                        ConstValue::Array(xs) => xs.iter().filter_map(|x| if let ConstValue::String(s) = x { Some(s.to_string()) } else { None }).collect(),
                        ConstValue::String(s) => vec![s.to_string()],
                        _ => Vec::new(),
                    })
                    .unwrap_or_default();
                (!expression.is_empty()).then_some((expression, imports))
            }
            _ => None,
        });
        return Some(Deprecation { level, message: string_arg(a, "message"), replace_with });
    }
    if annotations.iter().any(|a| a.class_id == java_deprecated) {
        return Some(Deprecation { level: Level::Warning, message: None, replace_with: None });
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
    let annotations = original.data().annotations.get()?;
    deprecation_of_annotations(annotations, ctx.language().language_version)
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
        CallableKind::Property => accessor_deprecation().or_else(|| callable_deprecation(ctx, c)),
        _ => callable_deprecation(ctx, c),
    }
}

fn class_deprecation(ctx: &CheckerContext<'_>, c: ClassSymbol) -> Option<Deprecation> {
    deprecation_of_annotations(c.data().annotations.get()?, ctx.language().language_version)
}

/// `getMessageWithReplacement`.
fn message_with_replacement(d: &Deprecation) -> String {
    let message = d.message.as_deref().unwrap_or("").trim().to_string();
    let Some((expression, imports)) = &d.replace_with else { return message };
    let mut s = String::new();
    if !message.is_empty() {
        s.push_str(&message);
        if !message.ends_with('.') {
            s.push('.');
        }
        s.push(' ');
    }
    s.push_str(&format!("Replace with '{expression}'"));
    if !imports.is_empty() {
        s.push_str(" and import ");
        s.push_str(&imports.iter().map(|i| format!("'{i}'")).collect::<Vec<_>>().join(", "));
    }
    s.push('.');
    s
}

/// `OPTIONAL_SENTENCE`.
fn optional_sentence(s: &str) -> String {
    if s.trim().is_empty() {
        return String::new();
    }
    let mut out = format!(" {}", s.trim());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn report(source: Source, name: &str, d: &Deprecation, reporter: &mut Reporter<'_>) {
    let factory = match d.level {
        Level::Warning => "DEPRECATION",
        Level::Error | Level::Hidden => "DEPRECATION_ERROR",
    };
    reporter.report(source, factory, vec![name.to_string(), optional_sentence(&message_with_replacement(d))]);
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
        ExprKind::Assignment { lvalue, .. } => (e.at(lvalue), CallSite::Write),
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
    let original = crate::member_scopes::original_or_self(symbol);
    let name = if original.kind() == CallableKind::EnumEntry && original.data().origin.is_java() {
        let ty = *original.data().return_type.get().expect("Java enum entry type");
        format!("enum entry {}: {}", symbol.name().as_str(), super::super::renderers::TypeRenderer::new(&[ty]).render(ty))
    } else {
        symbol.name().as_str().to_string()
    };
    if let ExprKind::DelegatedConstructorCall { .. } = e.expr.kind {
        if let Some(d) = callable_deprecation(ctx, symbol) {
            report(source, &name, &d, reporter);
        }
        return;
    }
    // `getWorstDeprecation`: a constructor is also deprecated through its class.
    let mut worst = use_site_deprecation(ctx, symbol, call_site);
    if symbol.kind() == CallableKind::Constructor {
        let class = symbol.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id));
        if let Some(cd) = class.and_then(|c| class_deprecation(ctx, c)) {
            if worst.as_ref().is_none_or(|w| cd.level > w.level) {
                worst = Some(cd);
            }
        }
    }
    if let Some(d) = worst {
        let name = if symbol.kind() == CallableKind::Constructor { symbol.data().dispatch_class.map(|c| c.short_name().as_str().to_string()).unwrap_or(name.clone()) } else { name.clone() };
        report(source, &name, &d, reporter);
    }
    report_call_to_deprecated_override_of_hidden(ctx, &target, symbol, source, &name, reporter);
}

/// `reportCallToDeprecatedOverrideOfHidden`: calls of overrides of JDK members that Kotlin hides
/// in their declaring class (`ArrayList.getFirst()` of JDK 21, KT-65440).
fn report_call_to_deprecated_override_of_hidden(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, symbol: CallableSymbol, source: Source, name: &str, reporter: &mut Reporter<'_>) {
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
    reporter.report(source, "DEPRECATION", vec![name.to_string(), optional_sentence(message)]);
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
    if let Some(d) = class_deprecation(ctx, symbol) {
        report(e.expr.source, symbol.class_id().short_name().as_str(), &d, reporter);
    }
    // Accessing the companion is the last transition of `TA -> Owner ~> Companion`.
    let Some(companion) = q.accessed_object.filter(|_| q.resolved_to_companion_object) else { return };
    let Some(d) = class_deprecation(ctx, companion) else { return };
    let name = companion.class_id().short_name();
    let recently_fixed = e.arena.body_id().is_some_and(|body| {
        q.non_fatal_diagnostics.iter().any(|x| matches!(ctx.bodies.cone(body, *x), Some(crate::body::cone::ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed)))
    });
    let feature = crate::checkers::features::ReportDeprecatedCompanionInDelegation;
    if d.level != Level::Warning && recently_fixed && !crate::checkers::features::supports(ctx.language(), feature) {
        reporter.report(
            e.expr.source,
            "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING",
            vec![name.to_string(), optional_sentence(&message_with_replacement(&d)), "This will become an error in language version 2.5. See: https://youtrack.jetbrains.com/issue/KTLC-408".to_string()],
        );
        return;
    }
    report(e.expr.source, name.as_str(), &d, reporter);
}

/// `FirDeprecatedTypeChecker`.
pub fn deprecated_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    if !t.type_ref.source.is_real() {
        return;
    }
    let Some(ty) = t.ty else { return };
    let abbreviated = ty.attrs().abbreviation.unwrap_or(ty);
    let Some(symbol) = abbreviated.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    if let Some(d) = class_deprecation(ctx, symbol) {
        report(t.type_ref.source, symbol.class_id().short_name().as_str(), &d, reporter);
    }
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
        if parent.is_none() && no_deprecation_on_imports {
            class_id = class_id.and_then(|c| c.outer());
        }
        while let Some(id) = class_id {
            if let Some(symbol) = ctx.r.class_like(ctx.session, id) {
                if let Some(d) = class_deprecation(ctx, symbol) {
                    report(import.source, id.short_name().as_str(), &d, reporter);
                }
            }
            class_id = id.outer();
        }
    }
}
