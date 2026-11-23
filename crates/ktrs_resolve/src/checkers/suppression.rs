//! `@Suppress` handling.
//!
//! Port of `AbstractDiagnosticCollector.getDiagnosticsSuppressedForContainer`,
//! `AbstractDiagnosticCollectorVisitor.addSuppressedDiagnosticsToContext`,
//! `CheckerContext.isDiagnosticSuppressed` and the pending reporter's commit semantics
//! (compiler/fir/checkers/checkers.{api,common}/src/org/jetbrains/kotlin/fir/analysis/{collectors,
//! checkers/context}/*.kt, compiler/frontend.common/src/org/jetbrains/kotlin/diagnostics/impl/
//! PendingDiagnosticsReporterImpl.kt) and of `FirAnnotationExpressionChecker.checkErrorSuppression`
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream, a diagnostic is dropped when the checker context of its element (or of the checker
//! that reported it) has the diagnostic suppressed; the context accumulates the `@Suppress`
//! arguments of all enclosing annotation containers. Annotation containers enclose their
//! elements syntactically, so here a diagnostic is suppressed when an annotation container on
//! the CST path from its element to the file root suppresses it. This applies to diagnostics of
//! all phases of a file (header phases, error nodes and checkers) in one place.

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{AnnotationUseSiteTarget, ArgumentKind, Body, Expr, ExprId, ExprKind, LiteralValue, Source, TypeRefKind};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::diagnostics::Diagnostic;
use crate::scopes::{importing::file_scopes, ScopeClassifier};

use super::context::{BodyResults, Reporter};
use super::factory::{find, FactorySeverity};
use super::non_suppressible::FIR_NON_SUPPRESSIBLE_ERROR_NAMES;

const SUPPRESS_ALL_INFOS: &str = "infos";
const SUPPRESS_ALL_WARNINGS: &str = "warnings";
const SUPPRESS_ALL_ERRORS: &str = "errors";

/// The suppressions of one annotation container.
#[derive(Default, Debug, Clone)]
struct Suppressed {
    names: Vec<String>,
}

impl Suppressed {
    fn suppresses(&self, factory: &str) -> bool {
        // `ERROR_SUPPRESSION` (a warning about a suppressed error) cannot be suppressed.
        if factory == "ERROR_SUPPRESSION" {
            return false;
        }
        let by_all = match find(factory).map(|f| f.severity) {
            Some(FactorySeverity::Info) => self.has(SUPPRESS_ALL_INFOS),
            Some(FactorySeverity::Warning) => self.has(SUPPRESS_ALL_WARNINGS),
            Some(FactorySeverity::Error) => self.has(SUPPRESS_ALL_ERRORS),
            // Diagnostics of phases outside the factory table (e.g. syntax errors) are errors.
            None => self.has(SUPPRESS_ALL_ERRORS),
        };
        by_all || self.has(factory)
    }

    fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }
}

/// A `@Suppress` annotation call with its literal arguments.
struct SuppressCall {
    /// The annotation entry.
    source: Source,
    /// Its use-site target (`@get:Suppress(...)`).
    target: Option<AnnotationUseSiteTarget>,
    /// The string literal arguments with their sources.
    names: Vec<(String, Source)>,
}

/// Suppressions of one file, by annotation container CST node.
#[derive(Default)]
pub struct Suppressions {
    by_container: FxHashMap<NodeId, Suppressed>,
}

impl Suppressions {
    /// Collects the `@Suppress` annotations of a file (file annotations, declarations, type refs
    /// and annotated expressions). Reports `ERROR_SUPPRESSION` on suppressed error names.
    pub fn collect(
        r: &crate::session::Resolver,
        session: ktrs_sema::symbols::SessionId,
        file_idx: u32,
        tree: &SyntaxTree,
        bodies: &dyn BodyResults,
        reporter: &mut Reporter<'_>,
    ) -> Suppressions {
        let file = r.session(session).file(file_idx);
        let suppress = standard_class_ids_suppress();
        let mut calls: Vec<SuppressCall> = Vec::new();
        let mut is_suppress_by_name: FxHashMap<Vec<Name>, bool> = FxHashMap::default();
        let mut resolve_by_name = |qualifier: Vec<Name>| -> bool {
            *is_suppress_by_name.entry(qualifier.clone()).or_insert_with(|| resolves_to(r, session, file_idx, &qualifier, suppress))
        };
        // Arguments are constants after the constant evaluation phase (`"A" + "B"`).
        let evaluate = |arena: &Body, e: ExprId| crate::phases::annotations::string_constant(r, session, file_idx, arena, e);
        // Annotation calls of non-local declarations live in the file arena, their arguments in
        // the `arguments_body` arenas.
        for e in &file.exprs {
            if let ExprKind::AnnotationCall { type_ref, arguments_body, resolved, use_site_target, .. } = &e.kind {
                let is_suppress = match resolved {
                    Some(a) => a.ty.class_id() == Some(suppress),
                    None => match user_qualifier(&file.type_ref(*type_ref).kind) {
                        Some(q) => resolve_by_name(q),
                        None => false,
                    },
                };
                if is_suppress {
                    let arena = bodies.resolved(*arguments_body).map(|(a, _)| a).unwrap_or_else(|| file.body(*arguments_body));
                    calls.push(SuppressCall { source: e.source, target: *use_site_target, names: literal_arguments(&evaluate, arena, e) });
                }
            }
        }
        for i in 0..file.bodies.len() {
            let body = ktrs_sema::hir::BodyId::new(i as u32);
            let arena = bodies.resolved(body).map(|(a, _)| a).unwrap_or_else(|| file.body(body));
            for e in &arena.exprs {
                if let ExprKind::AnnotationCall { type_ref, arguments_body, resolved, use_site_target, .. } = &e.kind {
                    if *arguments_body != body {
                        continue;
                    }
                    let is_suppress = match resolved {
                        Some(a) => a.ty.class_id() == Some(suppress),
                        None => match user_qualifier(&arena.type_ref(*type_ref).kind) {
                            Some(q) => resolve_by_name(q),
                            None => false,
                        },
                    };
                    if is_suppress {
                        calls.push(SuppressCall { source: e.source, target: *use_site_target, names: literal_arguments(&evaluate, arena, e) });
                    }
                }
            }
        }
        let mut s = Suppressions::default();
        // A body arena keeps the raw annotation call next to its resolved copy; containers are
        // keyed by CST node, so duplicates merge.
        calls.sort_by_key(|c| c.source.node);
        calls.dedup_by_key(|c| c.source.node);
        for call in calls {
            if call.source.node.is_none() {
                continue;
            }
            let Some(container) = annotation_container(tree, NodeId(call.source.node.0)) else { continue };
            let container = target_container(tree, container, call.target);
            let mut entry = container.map(|c| s.by_container.entry(c).or_default());
            for (name, source) in call.names {
                if !reporter.settings.dont_warn_on_error_suppression {
                    let parameter = if FIR_NON_SUPPRESSIBLE_ERROR_NAMES.binary_search(&name.as_str()).is_ok() {
                        Some(name.clone())
                    } else if name == SUPPRESS_ALL_ERRORS {
                        Some("all errors".to_string())
                    } else {
                        None
                    };
                    if let Some(p) = parameter {
                        reporter.report(source, "ERROR_SUPPRESSION", vec![p]);
                    }
                }
                let name = match name.as_str() {
                    SUPPRESS_ALL_INFOS | SUPPRESS_ALL_WARNINGS | SUPPRESS_ALL_ERRORS => name,
                    _ => name.to_uppercase(),
                };
                if let Some(entry) = entry.as_mut() {
                    entry.names.push(name);
                }
            }
        }
        s
    }

    /// Whether `d` is suppressed by an enclosing `@Suppress`.
    pub fn is_suppressed(&self, tree: &SyntaxTree, d: &Diagnostic) -> bool {
        if self.by_container.is_empty() || d.source.node.is_none() {
            return false;
        }
        let mut cur = Some(NodeId(d.source.node.0));
        while let Some(n) = cur {
            if let Some(s) = self.by_container.get(&n) {
                if s.suppresses(d.factory) {
                    return true;
                }
            }
            cur = tree.parent(n);
        }
        false
    }

    /// Drops the suppressed diagnostics.
    pub fn retain(&self, tree: &SyntaxTree, diagnostics: &mut Vec<Diagnostic>) {
        diagnostics.retain(|d| !self.is_suppressed(tree, d));
    }
}

fn standard_class_ids_suppress() -> ClassId {
    standard_class_ids().annotations.suppress
}

/// Qualifier names of a user type ref without type arguments (`Suppress`, `kotlin.Suppress`).
fn user_qualifier(kind: &TypeRefKind) -> Option<Vec<Name>> {
    match kind {
        TypeRefKind::User { qualifier, .. } => Some(qualifier.iter().map(|p| p.name).collect()),
        _ => None,
    }
}

/// Whether the annotation type `qualifier` resolves to `target` in the file scopes (imports,
/// package members, default imports). The containing classes' nested classifiers are not
/// consulted: an annotation class named like `kotlin.Suppress` nested in an enclosing class is
/// not supported.
fn resolves_to(r: &crate::session::Resolver, session: ktrs_sema::symbols::SessionId, file_idx: u32, qualifier: &[Name], target: ClassId) -> bool {
    let Some((first, rest)) = qualifier.split_first() else { return false };
    if !rest.is_empty() {
        // A qualified name: package-qualified `kotlin.Suppress`.
        let fq = ktrs_sema::name::FqName::from_segments(qualifier.iter().copied());
        return fq == target.as_fq_name() && !target.is_nested();
    }
    let scopes = file_scopes(r, session, file_idx);
    for scope in &scopes.scopes {
        let mut found = None;
        scope.process_classifiers_by_name_with_substitution(r, session, *first, &mut |c, _| {
            if found.is_none() {
                if let ScopeClassifier::Class(c) = c {
                    found = Some(c.class_id());
                }
            }
        });
        if let Some(c) = found {
            return c == target;
        }
    }
    false
}

/// String literal arguments of a `@Suppress(names)` call (`unwrapVarargValue`), with sources.
fn literal_arguments(evaluate: &dyn Fn(&Body, ExprId) -> Option<String>, arena: &Body, call: &Expr) -> Vec<(String, Source)> {
    let ExprKind::AnnotationCall { arguments, resolved, .. } = &call.kind else { return Vec::new() };
    let mut out = Vec::new();
    match resolved {
        Some(a) => {
            for (name, e) in &a.argument_mapping {
                if name.as_str() == "names" {
                    collect_literals(evaluate, arena, *e, &mut out);
                }
            }
        }
        None => {
            for a in arguments {
                match &a.kind {
                    ArgumentKind::Named(n) | ArgumentKind::NamedSpread(n) if n.as_str() != "names" => {}
                    _ => collect_literals(evaluate, arena, a.expr, &mut out),
                }
            }
        }
    }
    out
}

fn collect_literals(evaluate: &dyn Fn(&Body, ExprId) -> Option<String>, arena: &Body, e: ExprId, out: &mut Vec<(String, Source)>) {
    let expr = arena.expr(e);
    match &expr.kind {
        ExprKind::Literal { value: LiteralValue::String(s), .. } => out.push((s.to_string(), expr.source)),
        ExprKind::VarargArguments { arguments, .. } | ExprKind::CollectionLiteral { elements: arguments } => {
            for a in arguments {
                collect_literals(evaluate, arena, *a, out);
            }
        }
        // `arrayOf("A", "B")` (raw or resolved).
        ExprKind::Call { callee, arguments, resolved, .. } if callee_name(callee).is_some_and(|n| n == "arrayOf") => {
            match resolved.as_deref().and_then(|r| r.argument_mapping.as_ref()) {
                Some(m) => m.iter().for_each(|a| collect_literals(evaluate, arena, a.expr, out)),
                None => arguments.iter().for_each(|a| collect_literals(evaluate, arena, a.expr, out)),
            }
        }
        _ => {
            if let Some(s) = evaluate(arena, e) {
                out.push((s, expr.source));
            }
        }
    }
}

fn callee_name(r: &ktrs_sema::hir::Reference) -> Option<&'static str> {
    use ktrs_sema::hir::Reference::*;
    match r {
        Named { name, .. } | Resolved { name, .. } | WithCandidate { name, .. } | ResolvedNamed { name, .. } => Some(name.as_str()),
        ResolvedError(e) => Some(e.name.as_str()),
        _ => None,
    }
}

/// The element a `@Suppress` with use-site target applies to, as FIR attaches the annotation:
/// on a property, `@get:`/`@set:`/`@setparam:` belong to the explicit accessor (its parameter),
/// `@field:`/`@delegate:` to the backing or delegate field, which contain nothing checked; on a
/// constructor parameter, every target but `@param:` belongs to the generated property, its
/// field or accessors, not to the parameter whose diagnostics are checked. `None`: it
/// suppresses nothing. Measured against kotlinc 2.4.21 (deprecation warnings and
/// EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR under each target). Other combinations are not
/// applicable to `@Suppress` and keep the container.
fn target_container(tree: &SyntaxTree, container: NodeId, target: Option<AnnotationUseSiteTarget>) -> Option<NodeId> {
    use AnnotationUseSiteTarget as U;
    let accessor = |keyword| {
        tree.children(container)
            .find(|&c| tree.kind(c) == PROPERTY_ACCESSOR && tree.children(c).any(|t| tree.kind(t) == keyword))
    };
    match (tree.kind(container), target) {
        (_, None | Some(U::All)) => Some(container),
        (PROPERTY, Some(U::PropertyGetter)) => accessor(GET_KEYWORD),
        (PROPERTY, Some(U::PropertySetter)) => accessor(SET_KEYWORD),
        (PROPERTY, Some(U::SetterParameter)) => accessor(SET_KEYWORD).and_then(|setter| {
            tree.children(setter).filter(|&c| tree.kind(c) == VALUE_PARAMETER_LIST).flat_map(|l| tree.children(l)).find(|&p| tree.kind(p) == VALUE_PARAMETER)
        }),
        (PROPERTY, Some(U::Field | U::PropertyDelegateField)) => None,
        (VALUE_PARAMETER, Some(U::Property | U::Field | U::PropertyGetter | U::PropertySetter | U::SetterParameter | U::PropertyDelegateField)) => None,
        _ => Some(container),
    }
}

/// The annotation container of an annotation entry: the declaration, type reference,
/// annotated expression or file the annotation belongs to.
fn annotation_container(tree: &SyntaxTree, entry: NodeId) -> Option<NodeId> {
    let mut cur = tree.parent(entry)?;
    loop {
        match tree.kind(cur) {
            MODIFIER_LIST | ANNOTATION => cur = tree.parent(cur)?,
            FILE_ANNOTATION_LIST => return Some(NodeId::ROOT),
            // An annotation on the first statement of a script/file without a declaration.
            _ => return Some(cur),
        }
    }
}
