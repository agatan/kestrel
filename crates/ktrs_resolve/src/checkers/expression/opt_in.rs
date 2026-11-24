//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirOptInUsageBaseChecker,FirOptInUsageAccessChecker}.kt,
//! type/FirOptInUsageTypeRefChecker.kt and core/compiler.common/src/org/jetbrains/kotlin/resolve/
//! checkers/{OptInNames,OptInDiagnosticMessageProvider}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! expression/FirOptInUsageQualifierChecker.kt, declaration/FirOptInEnumEntryChecker.kt and
//! FirOverrideChecker.checkOverriddenExperimentalities.
//! Modified: translated to Rust. `WasExperimental` and the experimentalities of type arguments
//! are not ported; the property of a `componentN` function is found for source classes only.

use ktrs_sema::hir::{Desugaring, ExprKind, Reference, ResolvedSymbol, SrcKind};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{AnnotationValue, CallableKind, CallableSymbol, ClassSymbol, ConstValue};
use ktrs_sema::types::TypeId;
use ktrs_syntax::NodeId;

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter, Sym, TypeRefNode};

/// `Experimentality`.
#[derive(Clone, Debug)]
pub struct Experimentality {
    marker: ClassId,
    is_error: bool,
    message: Option<String>,
    /// `fromSupertype`: a marker of `@SubclassOptInRequired` of a supertype.
    from_supertype: bool,
    /// `supertypeName`: the class of the annotated member (not part of equality upstream; only
    /// the override message reads it, from the first experimentality of a marker).
    supertype_name: Option<ktrs_sema::name::Name>,
}

impl PartialEq for Experimentality {
    fn eq(&self, other: &Self) -> bool {
        self.marker == other.marker && self.is_error == other.is_error && self.message == other.message && self.from_supertype == other.from_supertype
    }
}

/// `loadExperimentalities` of the callables a file references, by (callable, from setter): a
/// file references the same callables many times, and most have none.
pub type Memo = std::cell::RefCell<rustc_hash::FxHashMap<(CallableSymbol, bool), std::rc::Rc<[Experimentality]>>>;

/// [`callable_experimentalities`] of a referenced callable (from a fresh walk), memoized.
fn referenced_callable_experimentalities(ctx: &CheckerContext<'_>, c: CallableSymbol, from_setter: bool) -> std::rc::Rc<[Experimentality]> {
    if let Some(r) = ctx.opt_in.borrow().get(&(c, from_setter)) {
        return r.clone();
    }
    let mut out = Vec::new();
    callable_experimentalities(ctx, c, from_setter, &mut out, &mut Vec::new());
    let r: std::rc::Rc<[Experimentality]> = out.into();
    ctx.opt_in.borrow_mut().insert((c, from_setter), r.clone());
    r
}

fn requires_opt_in() -> ClassId {
    ktrs_sema::class_id!("kotlin/RequiresOptIn")
}

fn opt_in() -> ClassId {
    ktrs_sema::class_id!("kotlin/OptIn")
}

fn annotations_of_class(c: ClassSymbol) -> &'static [AnnotationValue] {
    c.data().annotations.get().map(|a| &a[..]).unwrap_or(&[])
}

fn annotations_of_callable(c: CallableSymbol) -> &'static [AnnotationValue] {
    c.data().annotations.get().map(|a| &a[..]).unwrap_or(&[])
}

/// `loadExperimentalityForMarkerAnnotation`.
fn marker_experimentality(ctx: &CheckerContext<'_>, marker: ClassId) -> Option<Experimentality> {
    let class = ctx.r.class_like(ctx.session, marker)?;
    let r = annotations_of_class(class).iter().find(|a| a.class_id == requires_opt_in())?;
    let level = r.arguments.iter().find(|(n, _)| n.as_str() == "level").map(|(_, v)| v);
    let is_error = !matches!(level, Some(ConstValue::Enum(_, e)) if e.as_str() == "WARNING");
    let message = r.arguments.iter().find(|(n, _)| n.as_str() == "message").and_then(|(_, v)| if let ConstValue::String(s) = v { Some(s.to_string()) } else { None });
    Some(Experimentality { marker, is_error, message, from_supertype: false, supertype_name: None })
}

fn add_from_annotations(ctx: &CheckerContext<'_>, annotations: &[AnnotationValue], out: &mut Vec<Experimentality>) {
    for a in annotations {
        if let Some(e) = marker_experimentality(ctx, a.class_id) {
            if !out.contains(&e) {
                out.push(e);
            }
        }
    }
}

/// `ConeKotlinType.addExperimentalities`.
fn add_from_type(ctx: &CheckerContext<'_>, t: TypeId, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    let t = t.attrs().abbreviation.unwrap_or(t).lower_bound_if_flexible();
    let Some(id) = t.class_id() else { return };
    if let Some(c) = ctx.r.class_like(ctx.session, id) {
        class_experimentalities(ctx, c, out, visited);
    }
    for a in crate::checkers::helpers::fully_expanded(ctx, t).type_arguments() {
        if let Some(x) = a.type_or_none() {
            add_from_type(ctx, x, out, visited);
        }
    }
}

fn class_experimentalities(ctx: &CheckerContext<'_>, c: ClassSymbol, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    if visited.contains(&Sym::Class(c)) {
        return;
    }
    visited.push(Sym::Class(c));
    if let Some(outer) = c.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o)) {
        class_experimentalities(ctx, outer, out, visited);
    }
    add_from_annotations(ctx, annotations_of_class(c), out);
}

fn subclass_opt_in_required() -> ClassId {
    ClassId::from_string("kotlin/SubclassOptInRequired")
}

/// The marker classes of the `@SubclassOptInRequired` annotations among `annotations`.
fn subclass_opt_in_markers(annotations: &[AnnotationValue]) -> Vec<ClassId> {
    let mut out = Vec::new();
    for a in annotations.iter().filter(|a| a.class_id == subclass_opt_in_required()) {
        for (_, v) in &a.arguments {
            match v {
                ConstValue::Class(t) => out.extend(t.class_id()),
                ConstValue::Array(xs) => out.extend(xs.iter().filter_map(|x| if let ConstValue::Class(t) = x { t.class_id() } else { None })),
                _ => {}
            }
        }
    }
    out
}

/// `loadExperimentalitiesFromSupertype`: also the markers a class requires of its subclasses.
fn class_experimentalities_from_supertype(ctx: &CheckerContext<'_>, c: ClassSymbol, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    let first_visit = !visited.contains(&Sym::Class(c));
    class_experimentalities(ctx, c, out, visited);
    if !first_visit {
        return;
    }
    for marker in subclass_opt_in_markers(annotations_of_class(c)) {
        if let Some(e) = marker_experimentality(ctx, marker) {
            let e = Experimentality { from_supertype: true, ..e };
            if !out.contains(&e) {
                out.push(e);
            }
        }
    }
}

/// `FirOptInAnnotationCallChecker.getSubclassOptInApplicabilityAndMessage(class).first`.
fn is_subclass_opt_in_applicable(ctx: &CheckerContext<'_>, class: ClassSymbol) -> bool {
    use ktrs_sema::hir::{ClassKind, Modality};
    let status = ctx.r.class_status(class);
    !matches!(ctx.r.class_kind(class), Some(ClassKind::EnumClass | ClassKind::Object | ClassKind::AnnotationClass) | None)
        && !matches!(status.modality, Modality::Final | Modality::Sealed)
        && !status.has(ktrs_sema::symbols::status_flags::FUN_INTERFACE)
        && !class.class_id().is_local()
}

/// `loadExperimentalities` of a callable.
fn callable_experimentalities(ctx: &CheckerContext<'_>, c: CallableSymbol, from_setter: bool, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    let c = crate::member_scopes::original_or_self(c);
    if visited.contains(&Sym::Callable(c)) {
        return;
    }
    visited.push(Sym::Callable(c));
    let d = c.data();
    if c.kind() == CallableKind::Constructor {
        // `typeAliasConstructorInfo?.typeAliasSymbol ?: parentClassSymbol`.
        let owner = crate::calls::typealias_constructors::type_alias_of_constructor(c).or_else(|| d.dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)));
        if let Some(owner) = owner {
            class_experimentalities(ctx, owner, out, visited);
        }
    } else {
        if let Some(t) = d.return_type.get() {
            add_from_type(ctx, *t, out, visited);
        }
        if let Some(r) = d.signature.get().and_then(|s| s.receiver) {
            add_from_type(ctx, r, out, visited);
        }
    }
    if matches!(c.kind(), CallableKind::Function | CallableKind::Constructor) {
        if let Some(sig) = d.signature.get() {
            for p in &sig.value_parameters {
                add_from_type(ctx, p.ty, out, visited);
            }
        }
    }
    // The property of a data class `componentN` function.
    if c.kind() == CallableKind::Function {
        if let Some(property) = component_property(ctx, c) {
            callable_experimentalities(ctx, property, false, out, visited);
        }
    }
    if from_setter {
        if let Some(s) = d.accessors.get().and_then(|a| a.setter) {
            callable_experimentalities(ctx, s, false, out, visited);
        }
    }
    add_from_annotations(ctx, annotations_of_callable(c), out);
}

/// `DataClassResolver.isComponentLike` / `getComponentIndex` and the declared property named
/// like the primary constructor parameter of that index.
fn component_property(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<CallableSymbol> {
    use ktrs_sema::hir::{ClassKind, DeclKind};
    use ktrs_sema::symbols::Origin;
    let index: usize = c.name().as_str().strip_prefix("component")?.parse().ok()?;
    let class = c.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id))?;
    if !ctx.r.class_status(class).has(ktrs_sema::symbols::status_flags::DATA) || ctx.r.class_kind(class) != Some(ClassKind::Class) {
        return None;
    }
    let members = class.data().members.get()?;
    let primary = members.constructors.iter().copied().find(|k| match k.data().origin {
        Origin::Source { file, decl, .. } => matches!(&ctx.r.hir_file(file).decl(decl).kind, DeclKind::Constructor(k) if k.is_primary),
        _ => false,
    })?;
    let name = primary.data().signature.get()?.value_parameters.get(index.checked_sub(1)?)?.name;
    members.callables.get(&name)?.iter().copied().find(|m| m.kind() == CallableKind::Property && m.data().dispatch_class == Some(class.class_id()))
}

/// Whether `annotations` opt in to `marker` (`@Marker` or `@OptIn(Marker::class)`).
fn annotations_accept(annotations: &[AnnotationValue], marker: ClassId) -> bool {
    annotations.iter().any(|a| {
        a.class_id == marker
            || a.class_id == opt_in()
                && a.arguments.iter().any(|(_, v)| match v {
                    ConstValue::Class(t) => t.class_id() == Some(marker),
                    ConstValue::Array(xs) => xs.iter().any(|x| matches!(x, ConstValue::Class(t) if t.class_id() == Some(marker))),
                    _ => false,
                })
    })
}

/// `isExperimentalityAcceptableInContext`.
fn is_acceptable(ctx: &CheckerContext<'_>, arena: Option<Arena<'_>>, e: &Experimentality) -> bool {
    let fq = e.marker.as_fq_name().as_string();
    if ctx.settings.opt_in.iter().any(|o| *o == fq) {
        // The default settings opt in to nothing.
        crate::checkers::factory::mark_settings_dependent();
        return true;
    }
    for c in &ctx.containing_declarations {
        let annotations = match c.symbol {
            Some(Sym::Callable(s)) => annotations_of_callable(s),
            Some(Sym::Class(s)) => annotations_of_class(s),
            _ => &[],
        };
        if annotations_accept(annotations, e.marker) || e.from_supertype && subclass_opt_in_markers(annotations).contains(&e.marker) {
            return true;
        }
        // Members of local classes and anonymous objects keep their annotations in the body
        // arena (their symbols get none).
        if c.decl.annotations.iter().any(|a| annotation_call_accepts(ctx, a, c.arena.expr(*a), e.marker)) {
            return true;
        }
        // Generated declarations do not need opt-in (`isImplicitDeclaration`: an origin other
        // than `Source`; implicit constructors, default accessors and enum initializers are
        // source declarations).
        if matches!(c.decl.source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction | Desugaring::ClassDelegationField)) {
            return true;
        }
    }
    file_opts_in(ctx, e.marker) || arena.is_some_and(|a| statement_opts_in(ctx, a, e.marker))
}

/// `@file:OptIn(Marker::class)` / `@file:Marker`, matched by the written class name.
fn file_opts_in(ctx: &CheckerContext<'_>, marker: ClassId) -> bool {
    ctx.file.file_annotations.iter().any(|a| annotation_call_accepts(ctx, a, ctx.file.expr(*a), marker))
}

/// Annotated statements and expressions enclosing the checked one.
fn statement_opts_in(ctx: &CheckerContext<'_>, arena: Arena<'_>, marker: ClassId) -> bool {
    ctx.containing_exprs.iter().any(|e| arena.expr_annotations(*e).iter().any(|a| annotation_call_accepts(ctx, a, arena.expr(*a), marker)))
}

/// Whether an annotation call is `@Marker` or `@OptIn(Marker::class)`; written names are
/// compared when the call is not resolved.
fn annotation_call_accepts(ctx: &CheckerContext<'_>, _id: &ktrs_sema::hir::ExprId, call: &ktrs_sema::hir::Expr, marker: ClassId) -> bool {
    let ExprKind::AnnotationCall { callee, resolved, callee_source, .. } = &call.kind else { return false };
    let class = resolved.as_ref().and_then(|r| r.ty.class_id());
    let name_is = |id: ClassId| match class {
        Some(c) => c == id,
        None => callee.as_str() == id.short_name().as_str(),
    };
    if name_is(marker) {
        return true;
    }
    if !name_is(opt_in()) {
        return false;
    }
    // The marker classes are the `X::class` arguments: compare the written class names.
    let src = if call.source.node.is_none() { *callee_source } else { call.source };
    if src.node.is_none() {
        return false;
    }
    let text = ctx.tree.node_text(NodeId(src.node.0));
    let short = marker.short_name().as_str();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == ':')).any(|t| {
        t.strip_suffix("::class").is_some_and(|n| n == short || n.ends_with(&format!(".{short}")) || n == marker.as_fq_name().as_string())
    })
}

fn report(ctx: &CheckerContext<'_>, arena: Option<Arena<'_>>, experimentalities: &[Experimentality], source: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    report_not_accepted(ctx, arena, experimentalities, source, false, reporter)
}

/// `reportNotAcceptedExperimentalities`.
fn report_not_accepted(ctx: &CheckerContext<'_>, arena: Option<Arena<'_>>, experimentalities: &[Experimentality], source: ktrs_sema::hir::Source, errors_as_deprecation_warnings: bool, reporter: &mut Reporter<'_>) {
    for e in experimentalities {
        if is_acceptable(ctx, arena, e) {
            continue;
        }
        let fq = e.marker.as_fq_name().as_string();
        let verb = if e.is_error { "must" } else { "should" };
        if e.from_supertype {
            // `OptInInheritanceDiagnosticMessageProvider`.
            const PREFIX: &str = "This class or interface requires opt-in to be implemented";
            let applicable = matches!(ctx.containing_declarations.last().and_then(|c| c.symbol), Some(Sym::Class(k)) if is_subclass_opt_in_applicable(ctx, k));
            let message = match &e.message {
                Some(m) if !m.trim().is_empty() => format!("{PREFIX}: {m}"),
                _ if applicable => format!("{PREFIX}. Its usage {verb} be marked with '@{fq}', '@OptIn({fq}::class)' or '@SubclassOptInRequired({fq}::class)'"),
                _ => format!("{PREFIX}. Its usage {verb} be marked with '@{fq}' or '@OptIn({fq}::class)'"),
            };
            reporter.report(source, if e.is_error { "OPT_IN_TO_INHERITANCE_ERROR" } else { "OPT_IN_TO_INHERITANCE" }, vec![fq, message]);
            continue;
        }
        // `OptInUsagesDiagnosticMessageProviderForDeprecation` for an error reported as a warning.
        let deprecation = e.is_error && errors_as_deprecation_warnings;
        let message = match &e.message {
            Some(m) if !m.trim().is_empty() => m.clone(),
            _ if deprecation => format!("This declaration needs opt-in. Its usage {verb} be marked with '@{fq}' or '@OptIn({fq}::class)'. This will become an error in future releases"),
            _ => format!("This declaration needs opt-in. Its usage {verb} be marked with '@{fq}' or '@OptIn({fq}::class)'"),
        };
        let factory = if e.is_error && !deprecation { "OPT_IN_USAGE_ERROR" } else { "OPT_IN_USAGE" };
        reporter.report(source, factory, vec![fq, message]);
    }
}

/// `FirOptInUsageAccessChecker`.
pub fn opt_in_usage_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(e.expr.source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction | Desugaring::PropertyFromParameter)) {
        return;
    }
    if let Some(parent) = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])) {
        if matches!(parent.expr.kind, ExprKind::Assignment { lvalue, .. } if lvalue == e.id) {
            return;
        }
    }
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } | ExprKind::ComponentCall { callee, .. } => callee,
        ExprKind::Assignment { lvalue, .. } => match &e.at(*lvalue).expr.kind {
            ExprKind::QualifiedAccess { callee, .. } => {
                let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } = callee else { return };
                let out = referenced_callable_experimentalities(ctx, *c, true);
                report(ctx, Some(e.arena), &out, e.at(*lvalue).expr.source, reporter);
                return;
            }
            _ => return,
        },
        ExprKind::DelegatedConstructorCall { callee, callee_source, .. } => {
            // Class experimentalities are reported on the constructed type ref.
            let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } = callee else { return };
            let mut out = Vec::new();
            let from_enum = c.data().dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|k| ctx.r.class_kind(k) == Some(ktrs_sema::hir::ClassKind::EnumClass));
            if from_enum {
                // `isFromEnumClass`: no type ref reports the class.
                callable_experimentalities(ctx, *c, false, &mut out, &mut Vec::new());
            } else {
                add_from_annotations(ctx, annotations_of_callable(*c), &mut out);
            }
            report(ctx, Some(e.arena), &out, *callee_source, reporter);
            return;
        }
        _ => return,
    };
    let symbol = match callee {
        Reference::ResolvedNamed { symbol, .. } => *symbol,
        _ => return,
    };
    // `loadExperimentalitiesFromTypeArguments(expression.typeArguments)` (explicit or inferred).
    let type_arguments = match &e.expr.kind {
        ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => {
            resolved.as_deref().map(|r| r.type_arguments.to_vec()).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let mut from_type_arguments = Vec::new();
    for t in type_arguments.iter().filter_map(|a| a.type_or_none()) {
        add_from_type(ctx, t, &mut from_type_arguments, &mut Vec::new());
    }
    match symbol {
        ResolvedSymbol::Callable(c) => {
            let mut out = referenced_callable_experimentalities(ctx, c, false).to_vec();
            for x in from_type_arguments {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
            report(ctx, Some(e.arena), &out, e.expr.source, reporter)
        }
        ResolvedSymbol::Class(c) => {
            let mut out = Vec::new();
            class_experimentalities(ctx, c, &mut out, &mut Vec::new());
            report(ctx, Some(e.arena), &out, e.expr.source, reporter);
        }
        ResolvedSymbol::TypeParameter(_) => {}
    }
}

/// `FirOptInUsageQualifierChecker.checkNotAcceptedExperimentalities`: the experimentalities
/// found only through the companion object the qualifier stands for are errors since
/// `ReportOptInUsageOnCompanionObjectAccesses`, warnings before.
pub fn opt_in_usage_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::checkers::features::{supports, ReportDeprecatedCompanionInDelegation, ReportOptInUsageOnCompanionObjectAccesses};
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    let Some(symbol) = q.symbol else { return };
    let mut visited = Vec::new();
    let mut all = Vec::new();
    class_experimentalities(ctx, symbol, &mut all, &mut visited);
    let hard = all.len();
    if let Some(companion) = q.accessed_object.filter(|_| q.resolved_to_companion_object) {
        class_experimentalities(ctx, companion, &mut all, &mut visited);
    }
    // An implicit qualifier (the object of a statically imported member) has the source of
    // the access it is the receiver of.
    let source = if e.expr.source.node.is_none() {
        let Some(parent) = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])) else { return };
        parent.expr.source
    } else {
        e.expr.source
    };
    report(ctx, Some(e.arena), &all[..hard], source, reporter);
    if all.len() > hard {
        let recently_fixed = || {
            e.arena.body_id().is_some_and(|body| {
                q.non_fatal_diagnostics.iter().any(|x| matches!(ctx.bodies.cone(body, *x), Some(crate::body::cone::ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed)))
            })
        };
        let as_warnings = !supports(ctx.language(), ReportOptInUsageOnCompanionObjectAccesses) || !supports(ctx.language(), ReportDeprecatedCompanionInDelegation) && recently_fixed();
        report_not_accepted(ctx, Some(e.arena), &all[hard..], source, as_warnings, reporter);
    }
    // `checkMarkerUsedAsQualifier`: on the access the qualifier is the dispatch receiver of, a
    // marker among the qualifier's class and its containing classes, outside of the marker.
    let parent = ctx.containing_exprs.iter().rev().skip(1).map(|&p| e.at(p)).find(|p| match &p.expr.kind {
        ExprKind::QualifiedAccess { resolved: Some(r), .. } | ExprKind::Call { resolved: Some(r), .. } => r.dispatch_receiver == Some(e.id),
        _ => false,
    });
    let Some(parent) = parent else { return };
    let mut class = Some(symbol);
    while let Some(c) = class {
        let inside = ctx.containing_declarations.iter().any(|d| d.symbol == Some(Sym::Class(c)));
        if is_experimental_marker(c) && !inside {
            reporter.report(parent.expr.source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN", vec![]);
        }
        class = c.class_id().outer().and_then(|id| ctx.r.class_like(ctx.session, id));
    }
}

/// `FirOptInEnumEntryChecker`: an entry without initializer calls the primary constructor.
pub fn opt_in_enum_entry_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::DeclKind;
    use ktrs_sema::symbols::Origin;
    let DeclKind::EnumEntry { initializer: None, .. } = &d.decl.kind else { return };
    let Some(class) = d.callable().and_then(|c| c.data().dispatch_class).and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    let Some(members) = class.data().members.get() else { return };
    let primary = members.constructors.iter().copied().find(|k| match k.data().origin {
        Origin::Source { file, decl, .. } => matches!(&ctx.r.hir_file(file).decl(decl).kind, DeclKind::Constructor(k) if k.is_primary),
        _ => false,
    });
    let Some(primary) = primary else { return };
    let mut out = Vec::new();
    add_from_annotations(ctx, annotations_of_callable(primary), &mut out);
    if !crate::checkers::features::supports(ctx.language(), crate::checkers::features::CheckOptInOnPureEnumEntries) {
        out.iter_mut().for_each(|e| e.is_error = false);
    }
    report(ctx, Some(d.arena), &out, d.decl.source, reporter);
}

/// `FirOverrideChecker.checkOverriddenExperimentalities` and
/// `reportNotAcceptedOverrideExperimentalities`: the markers on the overridden members that
/// the override neither carries nor opts in to.
pub(crate) fn check_overridden_experimentalities(
    ctx: &CheckerContext<'_>,
    arena: Arena<'_>,
    member: CallableSymbol,
    decl: &ktrs_sema::hir::Decl,
    class_decl: &ktrs_sema::hir::Decl,
    class: ClassSymbol,
    overridden: &[CallableSymbol],
    reporter: &mut Reporter<'_>,
) {
    let mut out: Vec<Experimentality> = Vec::new();
    for &o in overridden {
        let unwrapped: &[CallableSymbol] = if crate::member_scopes::is_intersection_override(o) { &o.data().intersections } else { std::slice::from_ref(&o) };
        for &o in unwrapped {
            let class_name = o.data().id.class.map(|c| c.short_name());
            for a in annotations_of_callable(o) {
                if let Some(e) = marker_experimentality(ctx, a.class_id) {
                    if !out.contains(&e) {
                        out.push(Experimentality { supertype_name: class_name, ..e });
                    }
                }
            }
        }
    }
    if out.is_empty() {
        return;
    }
    // `symbol.isExperimentalityAcceptable`: the override's own annotations, those of its
    // primary constructor parameter, or a generated declaration.
    let parameter = match &decl.kind {
        ktrs_sema::hir::DeclKind::Property(p) => p.from_parameter.map(|id| arena.decl(id)),
        _ => None,
    };
    for e in &out {
        let own = annotations_accept(annotations_of_callable(member), e.marker)
            || decl.annotations.iter().any(|a| annotation_call_accepts(ctx, a, arena.expr(*a), e.marker))
            || parameter.is_some_and(|p| p.annotations.iter().any(|a| annotation_call_accepts(ctx, a, arena.expr(*a), e.marker)))
            || matches!(decl.source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction));
        // The containing class is the innermost annotation container of the override.
        let in_class = annotations_accept(annotations_of_class(class), e.marker) || class_decl.annotations.iter().any(|a| annotation_call_accepts(ctx, a, arena.expr(*a), e.marker));
        if own || in_class || is_acceptable(ctx, Some(arena), e) {
            continue;
        }
        let fq = e.marker.as_fq_name().as_string();
        let verb = if e.is_error { "must" } else { "should" };
        // `OptInNames.buildOverrideMessage`.
        let supertype = e.supertype_name.map(|n| n.as_str().to_string()).unwrap_or_else(|| "???".into());
        let marker_message = match e.message.as_deref().filter(|m| !m.trim().is_empty()) {
            Some(m) if m.ends_with('.') => format!("{m} "),
            Some(m) => format!("{m}. "),
            None => String::new(),
        };
        let message = format!("Base declaration of supertype '{supertype}' needs opt-in. {marker_message}The declaration override {verb} be annotated with '@{fq}' or '@OptIn({fq}::class)'");
        reporter.report(decl.source, if e.is_error { "OPT_IN_OVERRIDE_ERROR" } else { "OPT_IN_OVERRIDE" }, vec![fq, message]);
    }
}

/// `FirOptInUsageTypeRefChecker` (class and type alias references).
pub fn opt_in_usage_type_ref_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    if !t.type_ref.source.is_real() {
        return;
    }
    let Some(ty) = t.ty else { return };
    // The type ref of a `vararg` parameter is resolved to the array type (`vararg a: UInt` is
    // `UIntArray`); the collector passes the element type.
    let vararg_array = ctx.containing_declarations.last().and_then(|c| match (&c.decl.kind, c.symbol) {
        (ktrs_sema::hir::DeclKind::ValueParameter(vp), Some(Sym::Callable(p))) if vp.is_vararg && vp.type_ref == t.id && !t.nested => p.data().return_type.get().copied(),
        _ => None,
    });
    let ty = vararg_array.unwrap_or(ty);
    let expanded = crate::checkers::helpers::fully_expanded(ctx, ty).lower_bound_if_flexible();
    let ty = expanded.attrs().abbreviation.unwrap_or(ty).lower_bound_if_flexible();
    let Some(c) = ty.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    // `typeAliasExpandedSymbol ?: symbol`.
    let processed = if expanded.attrs().abbreviation.is_some() { expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).unwrap_or(c) } else { c };
    // Not the type ref of the annotation call being visited (`@RequiresOptIn`, `@Marker`).
    let is_annotation_type = ctx.calls_or_assignments.last().is_some_and(|&(body, call)| {
        body == t.arena.body_id() && matches!(t.arena.expr(call).kind, ExprKind::AnnotationCall { type_ref, .. } if type_ref == t.id)
    });
    if !is_annotation_type {
        let class_id = processed.class_id();
        if class_id == requires_opt_in() || class_id == opt_in() {
            reporter.report(t.type_ref.source, "OPT_IN_CAN_ONLY_BE_USED_AS_ANNOTATION", vec![]);
        } else if is_experimental_marker(processed) {
            reporter.report(t.type_ref.source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN", vec![]);
        } else if let ktrs_sema::hir::TypeRefKind::User { qualifier, .. } = &t.type_ref.kind {
            // `checkContainingClasses(source, qualifier)`: a marker named in the qualifier.
            let mut outer = processed.class_id().outer();
            while let Some(o) = outer.and_then(|id| ctx.r.class_like(ctx.session, id)) {
                if qualifier.iter().any(|p| p.name == o.class_id().short_name()) && is_experimental_marker(o) {
                    reporter.report(t.type_ref.source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN", vec![]);
                }
                outer = o.class_id().outer();
            }
        }
    }
    // `typeRef in containingClass.resolvedSuperTypeRefs`.
    let is_supertype_ref = ctx.containing_declarations.last().is_some_and(|k| match &k.decl.kind {
        ktrs_sema::hir::DeclKind::Class(class) | ktrs_sema::hir::DeclKind::AnonymousObject(class) => k.arena.body_id() == t.arena.body_id() && class.super_types.contains(&t.id),
        _ => false,
    });
    let mut out = Vec::new();
    if is_supertype_ref {
        class_experimentalities_from_supertype(ctx, c, &mut out, &mut Vec::new());
        // `typeAliasExpandedSymbol`.
        if expanded.attrs().abbreviation.is_some() {
            if let Some(k) = expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) {
                class_experimentalities_from_supertype(ctx, k, &mut out, &mut Vec::new());
            }
        }
    } else {
        class_experimentalities(ctx, c, &mut out, &mut Vec::new());
        // `typeAliasExpandedSymbol`.
        if expanded.attrs().abbreviation.is_some() {
            if let Some(k) = expanded.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) {
                class_experimentalities(ctx, k, &mut out, &mut Vec::new());
            }
        }
    }
    // `loadExperimentalitiesFromConeArguments(coneType.typeArguments)`.
    for a in ty.type_arguments() {
        if let Some(x) = a.type_or_none() {
            add_from_type(ctx, x, &mut out, &mut Vec::new());
        }
    }
    report(ctx, Some(t.arena), &out, t.type_ref.source, reporter);
}

/// `FirOptInAnnotationCallChecker`.
pub fn opt_in_annotation_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{ClassKind, Modality};
    let ExprKind::AnnotationCall { arguments, arguments_body, .. } = &e.expr.kind else { return };
    let Some(class_id) = crate::checkers::declaration::annotation_target::annotation_class(ctx, e.arena, e.id).and_then(|t| t.class_id()) else { return };
    let is_opt_in = class_id == opt_in();
    if !is_opt_in && class_id != subclass_opt_in_required() {
        return;
    }
    if is_opt_in && arguments.is_empty() {
        reporter.report(e.expr.source, "OPT_IN_WITHOUT_ARGUMENTS", vec![]);
        return;
    }
    if !is_opt_in {
        // An annotated object literal (a final class) is the containing declaration of its
        // annotations.
        let on_object_literal = ctx.containing_exprs.len().checked_sub(2).is_some_and(|i| {
            let annotated = ctx.containing_exprs[i];
            matches!(e.arena.expr(annotated).kind, ExprKind::AnonymousObject(_)) && e.arena.expr_annotations(annotated).contains(&e.id)
        });
        if on_object_literal {
            reporter.report(e.expr.source, "SUBCLASS_OPT_IN_INAPPLICABLE", vec!["final class".into()]);
            return;
        }
        let containing_class = match ctx.containing_declarations.last().and_then(|c| c.symbol) {
            Some(Sym::Class(class)) if matches!(class.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) => Some(class),
            _ => None,
        };
        if let Some(class) = containing_class {
            // `getSubclassOptInApplicabilityAndMessage`.
            let kind = ctx.r.class_kind(class);
            let representation = match kind {
                Some(ClassKind::Interface) => "interface",
                Some(ClassKind::EnumClass) => "enum class",
                Some(ClassKind::EnumEntry) => "enum entry",
                Some(ClassKind::AnnotationClass) => "annotation class",
                Some(ClassKind::Object) => "object",
                _ => "class",
            };
            let status = ctx.r.class_status(class);
            let message = if matches!(kind, Some(ClassKind::EnumClass | ClassKind::Object | ClassKind::AnnotationClass)) {
                Some(representation.to_string())
            } else if status.modality == Modality::Final {
                Some(format!("final {representation}"))
            } else if status.modality == Modality::Sealed {
                Some(format!("sealed {representation}"))
            } else if status.has(ktrs_sema::symbols::status_flags::FUN_INTERFACE) {
                Some("fun interface".to_string())
            } else if class.class_id().is_local() {
                Some(format!("local {representation}"))
            } else {
                None
            };
            if let Some(message) = message {
                reporter.report(e.expr.source, "SUBCLASS_OPT_IN_INAPPLICABLE", vec![message]);
                return;
            }
        }
    }
    let args_arena = match e.arena {
        Arena::Body(b, a) if b == *arguments_body => Some(Arena::Body(b, a)),
        _ => ctx.bodies.resolved(*arguments_body).map(|(a, _)| Arena::Body(*arguments_body, a)),
    };
    let Some(args_arena) = args_arena else { return };
    // `extractClassesAndSourcesFromArgument`: the class literals of the argument.
    let mut literals: Vec<ktrs_sema::hir::ExprId> = Vec::new();
    let mut stack: Vec<ktrs_sema::hir::ExprId> = arguments.iter().rev().map(|a| a.expr).collect();
    while let Some(x) = stack.pop() {
        match &args_arena.expr(x).kind {
            ExprKind::GetClass { .. } => literals.push(x),
            ExprKind::CollectionLiteral { elements } => stack.extend(elements.iter().rev().copied()),
            ExprKind::VarargArguments { arguments, .. } => stack.extend(arguments.iter().rev().copied()),
            ExprKind::Call { arguments, .. } => stack.extend(arguments.iter().rev().map(|a| a.expr)),
            _ => {}
        }
    }
    for x in literals {
        let literal = args_arena.expr(x);
        // `KClass<X>`: the regular class `X`.
        let Some(argument) = literal.ty.and_then(|t| t.type_arguments().first().and_then(|p| p.type_or_none())) else { continue };
        let Some(marker) = crate::checkers::helpers::fully_expanded(ctx, argument).class_id() else { continue };
        let Some(class) = ctx.r.class_like(ctx.session, marker) else { continue };
        if !matches!(class.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) || marker_experimentality(ctx, marker).is_some() {
            continue;
        }
        let factory = if is_opt_in { "OPT_IN_ARGUMENT_IS_NOT_MARKER" } else { "SUBCLASS_OPT_IN_ARGUMENT_IS_NOT_MARKER" };
        reporter.report(literal.source, factory, vec![marker.as_fq_name().as_string()]);
    }
}

/// `getAnnotationClassForOptInMarker`: the annotation call is an opt-in requirement marker.
fn is_marker_call(ctx: &CheckerContext<'_>, arena: Arena<'_>, a: ktrs_sema::hir::ExprId) -> bool {
    crate::checkers::declaration::annotation_target::annotation_class(ctx, arena, a)
        .and_then(|t| t.class_id())
        .and_then(|id| ctx.r.class_like(ctx.session, id))
        .is_some_and(is_experimental_marker)
}

/// `isExperimentalMarker`: a regular class annotated with `@RequiresOptIn`.
fn is_experimental_marker(c: ClassSymbol) -> bool {
    matches!(c.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) && annotations_of_class(c).iter().any(|x| x.class_id == requires_opt_in())
}

/// `FirOptInMarkedDeclarationChecker`.
pub fn opt_in_marked_declaration_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{AnnotationUseSiteTarget, DeclKind, Modifiers};
    let wrong_target = |reporter: &mut Reporter<'_>, a: ktrs_sema::hir::ExprId, target: &str| reporter.report(d.arena.expr(a).source, "OPT_IN_MARKER_ON_WRONG_TARGET", vec![target.into()]);
    for &a in &d.decl.annotations {
        if !is_marker_call(ctx, d.arena, a) {
            continue;
        }
        let ExprKind::AnnotationCall { use_site_target, .. } = &d.arena.expr(a).kind else { continue };
        match &d.decl.kind {
            DeclKind::PropertyAccessor(accessor) if accessor.is_getter => wrong_target(reporter, a, "getter"),
            // `moveOrDeleteIrrelevantAnnotations`: an annotation without use-site target of a
            // `val` parameter stays on the parameter only when it applies to parameters.
            DeclKind::ValueParameter(p) => {
                let moved = p.val_or_var.is_some()
                    && use_site_target.is_none()
                    && crate::checkers::declaration::annotation_target::allowed_targets_of_call(ctx, d.arena, a)
                        .is_some_and(|t| !t.contains(&crate::checkers::targets::KotlinTarget::ValueParameter));
                if !moved {
                    wrong_target(reporter, a, "parameter");
                }
            }
            // `symbol is FirLocalPropertySymbol`.
            DeclKind::Property(p) if d.decl.modifiers.has(Modifiers::LOCAL) || p.is_catch_parameter || p.is_for_loop_parameter || p.is_destructuring_container && p.is_local => {
                wrong_target(reporter, a, "variable")
            }
            _ => {}
        }
        if matches!(d.decl.kind, DeclKind::BackingField { .. }) || *use_site_target == Some(AnnotationUseSiteTarget::PropertyDelegateField) {
            wrong_target(reporter, a, "field");
        }
    }
    let receiver = match &d.decl.kind {
        DeclKind::Function(f) => f.receiver.as_ref(),
        DeclKind::Property(p) => p.receiver.as_ref(),
        _ => None,
    };
    for &a in receiver.iter().flat_map(|r| r.annotations.iter()) {
        if is_marker_call(ctx, d.arena, a) {
            wrong_target(reporter, a, "parameter");
        }
    }
}

/// `FirOptInAnnotationClassChecker`.
pub fn opt_in_annotation_class_checker(ctx: &CheckerContext<'_>, d: &crate::checkers::context::DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::checkers::targets::KotlinTarget;
    let Some(class) = d.class() else { return };
    if !annotations_of_class(class).iter().any(|a| a.class_id == requires_opt_in()) {
        return;
    }
    let ids = ktrs_sema::standard::standard_class_ids();
    let call_of = |id: ClassId| {
        d.decl.annotations.iter().copied().find(|&a| crate::checkers::declaration::annotation_target::annotation_class(ctx, d.arena, a).and_then(|t| t.class_id()) == Some(id))
    };
    if crate::checkers::declaration::annotation_class::retention(class) == Some("SOURCE") {
        if let Some(a) = call_of(ids.annotations.retention) {
            reporter.report(d.arena.expr(a).source, "OPT_IN_MARKER_WITH_WRONG_RETENTION", vec![]);
        }
    }
    // `OptInDescription.WRONG_TARGETS_FOR_MARKER`.
    let defaults = || KotlinTarget::ALL.into_iter().filter(|t| t.is_default()).collect();
    let wrong: Vec<&str> = crate::checkers::declaration::annotation_target::class_allowed_targets(class, defaults)
        .into_iter()
        .filter(|t| matches!(t, KotlinTarget::Expression | KotlinTarget::File | KotlinTarget::Type | KotlinTarget::TypeParameter))
        .map(|t| t.description())
        .collect();
    if !wrong.is_empty() {
        if let Some(a) = call_of(ids.annotations.target) {
            reporter.report(d.arena.expr(a).source, "OPT_IN_MARKER_WITH_WRONG_TARGET", vec![wrong.join(", ")]);
        }
    }
}
