//! SUPERTYPES phase.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirSupertypesResolution.kt (`FirSupertypeResolverVisitor`, `SupertypeComputationSession`,
//! `FirApplySupertypesTransformer`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust and restructured for parallel, lazy resolution:
//!
//! - *raw* supertypes of a class-like (`SupertypeComputationStatus.Computed`) are computed on
//!   demand from any thread and published once ([`raw_supertypes`]); the thread-local stack of
//!   classes being computed plays the role of `SupertypeComputationStatus.Computing`;
//! - loops are broken per class ([`ensure_supertypes`]): `breakLoopFor` runs from the class over
//!   the raw supertype graph, and the class's refs are replaced by loop errors when the class is
//!   on a loop; then type aliases are expanded in place and `ClassData.supertypes` /
//!   `ClassData.alias_expansion` are published.
//!
//! Upstream visits files sequentially and breaks loops per file over the classes computed so
//! far; deciding loop membership per class gives the same result for every class on a cycle.
//! Supertype generation by compiler plugins is not ported.

use std::cell::RefCell;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{DeclKind, Source, TypeRefId, TypeRefKind};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, SessionId};
use ktrs_sema::types::{ErrorKind, TypeId, TypeKind};
use ktrs_sema::typesystem::type_utils::unwrap_to_simple_type_using_lower_bound;

use crate::diagnostics::Diagnostic;
use crate::scopes::{self, lookup_super_classes, nested_classifier_scope, supertype_nested_classifier_scope, type_parameter_scope, Scope};
use crate::session::Resolver;
use crate::type_resolver::{cone_diag_to_diagnostic, ConeDiag, TypeResolutionConfiguration, TypeResolver};

/// A resolved supertype ref (or the expanded type ref of a type alias).
#[derive(Clone, Debug)]
pub struct SupertypeRef {
    pub source: Source,
    pub ty: TypeId,
    pub diagnostic: Option<ConeDiag>,
    /// `FirImplicitBuiltinTypeRef` (implicit `Any`), never replaced by loop errors.
    pub is_implicit_builtin: bool,
    /// Diagnostics of this ref's error type refs (itself and nested).
    pub diagnostics: Vec<Diagnostic>,
    /// The classes (unexpanded) of the annotations written on the ref, for the loop check of
    /// `typealias S = @S SomeAnnotation`.
    pub annotation_classes: Vec<ktrs_sema::name::ClassId>,
}

/// `SupertypeComputationStatus.Computed`.
#[derive(Debug)]
pub struct RawSupertypes {
    pub is_type_alias: bool,
    pub refs: Vec<SupertypeRef>,
    /// The classes of all annotation calls in the refs (nested ones included), for the
    /// resolution of their arguments (`ResolveSession::annotation_classes`).
    pub type_annotation_classes: Vec<(ktrs_sema::hir::ExprId, ktrs_sema::name::ClassId)>,
}

thread_local! {
    /// Classes whose raw supertypes are being computed on this thread.
    static COMPUTING: RefCell<Vec<ClassSymbol>> = const { RefCell::new(Vec::new()) };
    /// Classes being finalized on this thread (re-entrance guard of `ensure_supertypes`).
    static FINALIZING: RefCell<Vec<ClassSymbol>> = const { RefCell::new(Vec::new()) };
}

fn is_computing(sym: ClassSymbol) -> bool {
    COMPUTING.with(|c| c.borrow().contains(&sym))
}

/// Published raw supertypes of a source class-like, if computed.
pub(crate) fn published_raw(r: &Resolver, sym: ClassSymbol) -> Option<Arc<RawSupertypes>> {
    r.source_class(sym)?.1.raw_supertypes.get().cloned()
}

/// `resolveSpecificClassLikeSupertypes` (with `resolveRecursively = true`) for a source class
/// or type alias: the raw supertypes, computed and published on first request. `None` when the
/// class is being computed on this thread (`SupertypeComputationStatus.Computing`: upstream
/// returns a loop error type ref that callers ignore).
pub fn raw_supertypes(r: &Resolver, sym: ClassSymbol) -> Option<Arc<RawSupertypes>> {
    let (s, info) = r.source_class(sym).expect("raw supertypes of a non-source class");
    if let Some(v) = info.raw_supertypes.get() {
        return Some(v.clone());
    }
    if is_computing(sym) {
        return None;
    }
    COMPUTING.with(|c| c.borrow_mut().push(sym));
    let computed = compute_raw_supertypes(r, s.id, info.file_idx, info.decl, sym);
    COMPUTING.with(|c| c.borrow_mut().pop());
    let _ = info.raw_supertypes.set(Arc::new(computed));
    Some(info.raw_supertypes.get().expect("just set").clone())
}

fn compute_raw_supertypes(r: &Resolver, session: SessionId, file_idx: u32, decl: ktrs_sema::hir::DeclId, sym: ClassSymbol) -> RawSupertypes {
    let file = r.session(session).file(file_idx).clone();
    let d = file.decl(decl);
    let (refs, is_type_alias): (Vec<TypeRefId>, bool) = match &d.kind {
        DeclKind::Class(c) => (c.super_types.clone(), false),
        DeclKind::TypeAlias { expanded, .. } => (vec![*expanded], true),
        other => panic!("supertypes of {other:?}"),
    };
    let scopes = prepare_scopes(r, session, sym, false);
    let containing = containing_classes(r, session, sym);
    let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &containing };
    let mut tr = TypeResolver::new(r, session, file_idx, false);
    let mut out = Vec::with_capacity(refs.len());
    for id in refs {
        let type_ref = file.type_ref(id);
        let is_implicit_builtin = matches!(type_ref.kind, TypeRefKind::ImplicitBuiltin(_));
        let before = tr.diagnostics.len();
        let resolved = tr.resolve_type_ref(cfg, id).expect("supertype refs are explicit");
        let cone = unwrap_to_simple_type_using_lower_bound(resolved.ty);
        // Jump to type aliases in supertypes (`visitTypeAlias`).
        if let Some(alias) = cone.class_id().and_then(|c| r.class_like(session, c)).filter(|c| c.data().like == ClassLikeKind::TypeAlias) {
            if r.source_class(alias).is_some() {
                visit_type_alias(r, alias);
            }
        }
        let mut diagnostics: Vec<Diagnostic> = tr.diagnostics.drain(before..).collect();
        let (ty, diagnostic) = if !is_type_alias && matches!(cone.kind(), TypeKind::TypeParameter { .. }) && resolved.diagnostic.is_none() {
            let d = ConeDiag::TypeParameterSupertype;
            diagnostics.extend(cone_diag_to_diagnostic(r, session, file.id, type_ref.source, &d));
            (TypeId::error(ErrorKind::Other("type parameter supertype".into())), Some(d))
        } else {
            (resolved.ty, resolved.diagnostic)
        };
        let annotation_classes = tr.type_annotation_classes.iter().filter(|(a, _)| type_ref.annotations.contains(a)).map(|(_, c)| *c).collect();
        out.push(SupertypeRef { source: type_ref.source, ty, diagnostic, is_implicit_builtin, diagnostics, annotation_classes });
    }
    if is_type_alias {
        // `resolveTypeAliasSupertype(resolveRecursively = true)`: visit aliases nested in the
        // expansion's type arguments.
        visit_nested_type_aliases(r, session, out[0].ty);
    }
    RawSupertypes { is_type_alias, refs: out, type_annotation_classes: tr.type_annotation_classes }
}

/// `visitTypeAlias`.
fn visit_type_alias(r: &Resolver, alias: ClassSymbol) {
    let _ = raw_supertypes(r, alias);
}

fn visit_nested_type_aliases(r: &Resolver, session: SessionId, t: TypeId) {
    let Some(class) = t.lower_bound_if_flexible().class_id() else { return };
    let Some(sym) = r.class_like(session, class) else { return };
    if sym.data().like == ClassLikeKind::TypeAlias {
        if r.source_class(sym).is_some() {
            visit_type_alias(r, sym);
        }
    } else {
        for a in t.type_arguments() {
            if let Some(at) = a.type_or_none() {
                visit_nested_type_aliases(r, session, at);
            }
        }
    }
}

/// `classDeclarationsStack` for the class (its outer classes and itself).
fn containing_classes(r: &Resolver, session: SessionId, sym: ClassSymbol) -> Vec<ClassSymbol> {
    let mut v = Vec::new();
    let mut cur = Some(sym);
    while let Some(c) = cur {
        if c.data().like != ClassLikeKind::TypeAlias {
            v.push(c);
        }
        cur = if c.class_id().is_nested() { r.containing_class(session, c) } else { None };
    }
    v.reverse();
    v
}

/// `prepareScopes(classLikeDeclaration, forStaticNestedClass)`: scopes innermost first.
fn prepare_scopes(r: &Resolver, session: SessionId, sym: ClassSymbol, for_static_nested_class: bool) -> Vec<Scope> {
    let (s, info) = r.source_class(sym).expect("source class");
    let mut result = if r.is_companion(sym) && sym.class_id().is_nested() {
        match r.containing_class(session, sym) {
            Some(outer) => calculate_scopes(r, session, outer, false, true),
            None => Vec::new(),
        }
    } else if sym.class_id().is_nested() {
        match r.containing_class(session, sym) {
            Some(outer) => {
                let is_static = !r.is_inner(sym);
                calculate_scopes(r, session, outer, true, is_static || for_static_nested_class)
            }
            None => Vec::new(),
        }
    } else {
        scopes::file_scopes(r, s.id, info.file_idx).scopes.clone()
    };
    if !for_static_nested_class {
        let own: Vec<_> = sym.data().type_parameters.iter().copied().filter(|p| crate::session::is_own_type_parameter(*p, sym)).collect();
        if let Some(tp) = type_parameter_scope(&own) {
            result.insert(0, tp);
        }
    }
    result
}

/// `calculateScopes(outerClass, withCompanionScopes, forStaticNestedClass)`.
fn calculate_scopes(r: &Resolver, session: SessionId, outer: ClassSymbol, with_companion_scopes: bool, for_static_nested_class: bool) -> Vec<Scope> {
    resolve_all_supertypes(r, outer, &mut FxHashSet::default());
    let mut front = Vec::new();
    // `createOtherScopesForNestedClassesOrCompanion`, from higher to lower priority.
    front.extend(nested_classifier_scope(outer));
    if with_companion_scopes {
        if let Some(companion) = outer.data().companion_name().and_then(|n| r.class_like(session, outer.class_id().nested(n))) {
            front.extend(nested_classifier_scope(companion));
        }
    }
    for (t, _) in lookup_super_classes(r, session, outer, &|c| supertypes_for_scopes(r, session, c)) {
        front.extend(supertype_nested_classifier_scope(r, session, t));
    }
    let mut v = if outer.data().origin.is_source() { prepare_scopes(r, session, outer, for_static_nested_class) } else { Vec::new() };
    front.append(&mut v);
    front
}

/// `resolveAllSupertypes(classLikeDeclaration, supertypeRefs, visited)` for source classes.
fn resolve_all_supertypes(r: &Resolver, sym: ClassSymbol, visited: &mut FxHashSet<ClassSymbol>) {
    if !visited.insert(sym) || r.source_class(sym).is_none() || r.published_supertypes(sym).is_some() {
        return;
    }
    let Some(raw) = raw_supertypes(r, sym) else { return };
    let session = sym.data().origin.session().expect("source");
    for st in &raw.refs {
        if let Some(c) = st.ty.class_id().and_then(|c| r.class_like(session, c)) {
            resolve_all_supertypes(r, c, visited);
        }
    }
}

/// `SupertypeSupplier.forClass` of the computation session with `computePartialExpansion`.
fn supertypes_for_scopes(r: &Resolver, session: SessionId, c: ClassSymbol) -> Vec<TypeId> {
    let types: Vec<TypeId> = if let Some(p) = r.published_supertypes(c) {
        p.to_vec()
    } else if r.source_class(c).is_some() {
        match published_raw(r, c) {
            Some(raw) => raw.refs.iter().map(|x| x.ty).collect(),
            // Not computed: the declared refs that are already resolved (implicit builtins).
            None => implicit_supertypes(r, c),
        }
    } else {
        Vec::new()
    };
    types
        .into_iter()
        .filter(|t| matches!(t.kind(), TypeKind::Class { .. }))
        .map(|t| r.fully_expanded_type(session, t, &|a| alias_expansion_for_scopes(r, a)))
        .collect()
}

fn implicit_supertypes(r: &Resolver, c: ClassSymbol) -> Vec<TypeId> {
    let Some((file, decl)) = r.source_class_decl(c) else { return Vec::new() };
    match &file.decl(decl).kind {
        DeclKind::Class(cd) => cd
            .super_types
            .iter()
            .filter_map(|t| match &file.type_ref(*t).kind {
                TypeRefKind::ImplicitBuiltin(id) => Some(TypeId::class(*id, ktrs_sema::types::Args::new(), false)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `SupertypeSupplier.expansionForTypeAlias` of the computation session.
fn alias_expansion_for_scopes(r: &Resolver, alias: ClassSymbol) -> Option<TypeId> {
    if let Some(t) = alias.data().alias_expansion.get() {
        return Some(*t);
    }
    if r.source_class(alias).is_none() {
        return None;
    }
    published_raw(r, alias).map(|raw| raw.refs[0].ty).filter(|t| matches!(t.kind(), TypeKind::Class { .. }))
}

// ----------------------------------------------------------------------------- loops

/// Graph node data for `breakLoopFor`.
struct Node {
    is_type_alias: bool,
    supertypes: Vec<TypeId>,
    /// The annotation classes of the expanded type ref of a source type alias.
    annotations: Vec<ktrs_sema::name::ClassId>,
}

fn node_of(r: &Resolver, sym: ClassSymbol) -> Node {
    let is_type_alias = sym.data().like == ClassLikeKind::TypeAlias;
    if r.source_class(sym).is_some() {
        // Source declarations: the raw supertypes (published ones may have loops broken).
        return match raw_supertypes(r, sym) {
            Some(raw) => Node {
                is_type_alias,
                supertypes: raw.refs.iter().map(|x| x.ty).collect(),
                annotations: if is_type_alias { raw.refs.iter().flat_map(|x| x.annotation_classes.iter().copied()).collect() } else { Vec::new() },
            },
            None => Node { is_type_alias, supertypes: Vec::new(), annotations: Vec::new() },
        };
    }
    let supertypes = if is_type_alias {
        sym.data().alias_expansion.get().map(|t| vec![*t]).unwrap_or_default()
    } else {
        sym.data().supertypes.get().map(|s| s.to_vec()).unwrap_or_default()
    };
    Node { is_type_alias, supertypes, annotations: Vec::new() }
}

/// `SupertypeComputationSession.breakLoopFor` from `root`: the index of the first supertype ref
/// of `root` replaced by a loop error, `None` when `root` is in no loop. The refs are replaced
/// while they are iterated (`classLikeDeclaration in looped` after each one's check): those
/// checked before the loop through `root` was found are kept (`interface B : A, E` with `E`
/// leading back to `B` keeps `A`).
fn first_looped_supertype(r: &Resolver, root: ClassSymbol) -> Option<usize> {
    struct State {
        visited: FxHashSet<ClassSymbol>,
        looped: FxHashSet<ClassSymbol>,
        path: Vec<ClassSymbol>,
        root: ClassSymbol,
        root_looped_at: Option<usize>,
    }
    fn check(r: &Resolver, session: SessionId, st: &mut State, decl: Option<ClassSymbol>, was_subtyping_involved: bool, were_type_arguments_involved: bool) {
        let Some(decl) = decl else { return };
        debug_assert!(!was_subtyping_involved || !were_type_arguments_involved);
        // Library declarations cannot be part of a loop with sources.
        if !decl.data().origin.is_source() {
            return;
        }
        if st.visited.contains(&decl) {
            if let Some(pos) = st.path.iter().position(|d| *d == decl) {
                let tail: Vec<ClassSymbol> = st.path[pos..].to_vec();
                st.looped.extend(tail);
            }
            return;
        }
        st.path.push(decl);
        st.visited.insert(decl);
        let decl_session = decl.data().origin.session().unwrap_or(session);
        if decl.class_id().is_nested() {
            let parent = r.containing_class(decl_session, decl);
            check(r, session, st, parent, was_subtyping_involved, were_type_arguments_involved);
        }
        let node = node_of(r, decl);
        let is_subtyping_currently_involved = !node.is_type_alias;
        if were_type_arguments_involved && is_subtyping_currently_involved {
            st.path.pop();
            st.visited.remove(&decl);
            return;
        }
        let is_subtyping_involved = was_subtyping_involved || is_subtyping_currently_involved;
        // `typealias S = @S SomeAnnotation`.
        for a in &node.annotations {
            check(r, session, st, r.class_like(session, *a), was_subtyping_involved, were_type_arguments_involved);
        }
        let is_root = st.path.len() == 1 && decl == st.root;
        if is_root && st.looped.contains(&decl) {
            st.root_looped_at.get_or_insert(0);
        }
        for (i, t) in node.supertypes.iter().enumerate() {
            // `firClassLike(session) ?: firClassLike(declaration's session)`: a supertype of a
            // dependency's class resolves in the root's session first, so a source class that
            // substitutes the dependency's class closes a loop through it
            // (`classpathSubstitution/cyclicSupertype.kt`).
            let super_decl = t.class_id().and_then(|c| r.class_like(session, c).or_else(|| r.class_like(decl_session, c)));
            check(r, session, st, super_decl, is_subtyping_involved, were_type_arguments_involved);
            if !is_subtyping_involved {
                let mut visited_types: Vec<TypeId> = Vec::new();
                check_type_arguments(r, session, st, *t, was_subtyping_involved, &mut visited_types);
            }
            if is_root && st.looped.contains(&decl) {
                st.root_looped_at.get_or_insert(i);
            }
        }
        st.path.pop();
    }
    fn check_type_arguments(r: &Resolver, session: SessionId, st: &mut State, t: TypeId, was_subtyping_involved: bool, visited_types: &mut Vec<TypeId>) {
        if visited_types.contains(&t) {
            return;
        }
        visited_types.push(t);
        for a in t.type_arguments() {
            let Some(at) = a.type_or_none() else { continue };
            let at = at.lower_bound_if_flexible();
            if !matches!(at.kind(), TypeKind::Class { .. }) {
                continue;
            }
            // `lookupTag.toSymbol(session)`: in the root's session.
            let sym = at.class_id().and_then(|c| r.class_like(session, c));
            check(r, session, st, sym, was_subtyping_involved, true);
            check_type_arguments(r, session, st, at, was_subtyping_involved, visited_types);
        }
    }
    let session = root.data().origin.session().expect("source");
    let mut st = State { visited: FxHashSet::default(), looped: FxHashSet::default(), path: Vec::new(), root, root_looped_at: None };
    check(r, session, &mut st, Some(root), false, false);
    st.root_looped_at
}

// ----------------------------------------------------------------------------- publication

/// Publishes the final supertypes (or type alias expansion) of a source class-like:
/// `breakLoops` + `FirApplySupertypesTransformer` for one declaration. Idempotent and safe to
/// call from any thread.
pub fn ensure_supertypes(r: &Resolver, sym: ClassSymbol) {
    let d = sym.data();
    let is_alias = d.like == ClassLikeKind::TypeAlias;
    if d.supertypes.get().is_some() {
        return;
    }
    if FINALIZING.with(|f| f.borrow().contains(&sym)) {
        return;
    }
    FINALIZING.with(|f| f.borrow_mut().push(sym));
    let result = finalize(r, sym, is_alias);
    FINALIZING.with(|f| f.borrow_mut().pop());
    let Some((types, diagnostics)) = result else { return };
    if is_alias {
        let expansion = types[0];
        if d.supertypes.set(types.into_boxed_slice()).is_ok() {
            d.alias_expansion.set(expansion).expect("alias expansion published with supertypes");
            r.sink.report_all(diagnostics);
        }
    } else if d.supertypes.set(types.into_boxed_slice()).is_ok() {
        r.sink.report_all(diagnostics);
    }
}

fn finalize(r: &Resolver, sym: ClassSymbol, is_alias: bool) -> Option<(Vec<TypeId>, Vec<Diagnostic>)> {
    let raw = raw_supertypes(r, sym)?;
    let session = sym.data().origin.session().expect("source");
    let file = r.source_class_decl(sym).expect("source").0.id;
    let looped_from = first_looped_supertype(r, sym);
    let mut types = Vec::with_capacity(raw.refs.len());
    let mut diagnostics = Vec::new();
    for (i, x) in raw.refs.iter().enumerate() {
        if looped_from.is_some_and(|from| i >= from) && !x.is_implicit_builtin {
            let d = if is_alias { ConeDiag::RecursiveTypealiasExpansion } else { ConeDiag::LoopInSupertype };
            diagnostics.extend(cone_diag_to_diagnostic(r, session, file, x.source, &d));
            types.push(TypeId::error(ErrorKind::Other("loop in supertypes".into())));
            continue;
        }
        diagnostics.extend(x.diagnostics.iter().cloned());
        // `expandTypealiasInPlace`.
        let t = if x.is_implicit_builtin || x.diagnostic.is_some() || x.ty.is_error() {
            x.ty
        } else {
            r.fully_expanded_type(session, x.ty, &|a| final_alias_expansion(r, a))
        };
        types.push(t);
    }
    Some((types, diagnostics))
}

/// `getResolvedExpandedType` while applying supertypes: the published expansion, publishing it
/// first for source aliases.
fn final_alias_expansion(r: &Resolver, alias: ClassSymbol) -> Option<TypeId> {
    if let Some(t) = alias.data().alias_expansion.get() {
        return Some(*t);
    }
    if r.source_class(alias).is_none() {
        return None;
    }
    ensure_supertypes(r, alias);
    match alias.data().alias_expansion.get() {
        Some(t) => Some(*t),
        // Re-entered while finalizing: use the raw expansion.
        None => published_raw(r, alias).map(|raw| raw.refs[0].ty),
    }
}

/// Runs the SUPERTYPES phase for all class-likes of a file (`FirSupertypeResolverTransformer`).
pub fn resolve_file(r: &Resolver, session: SessionId, file_idx: u32) {
    let s = r.session(session);
    for sym in s.sources.file_symbols[file_idx as usize].decl_symbols.iter().flatten() {
        if let crate::source_provider::DeclSymbol::Class(c) = sym {
            ensure_supertypes(r, *c);
        }
    }
}

/// Raw supertypes of a source class whose publication is in progress on this thread (leaked:
/// only reachable through loops of type aliases).
pub fn unpublished_supertypes(r: &Resolver, sym: ClassSymbol) -> &'static [TypeId] {
    let types: Vec<TypeId> = published_raw(r, sym).map(|raw| raw.refs.iter().map(|x| x.ty).collect()).unwrap_or_default();
    Box::leak(types.into_boxed_slice())
}
