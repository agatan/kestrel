//! IMPORTS phase and import checks.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirImportResolveTransformer.kt, compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! resolve/transformers/ImportUtils.kt and the import checkers compiler/fir/checkers/
//! checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/FirImportsChecker.kt,
//! .../checkers/syntax/FirUnresolvedInMiddleOfImportChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; imports resolve lazily per file (other files' scopes may be
//! needed while resolving supertypes); the deprecation/opt-in status of imported classes
//! (`checkImportApiStatus`) and `OPERATOR_RENAMED_ON_IMPORT` are not checked yet.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{ClassKind, FileId, Import, Source};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, SessionId};

use crate::diagnostics::{Diagnostic, Positioning};
use crate::session::Resolver;
use crate::visibility;

/// `FirResolvedImport`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedImport {
    /// Source of the import directive.
    pub source: Source,
    pub imported_fq_name: FqName,
    pub is_all_under: bool,
    pub alias: Option<Name>,
    pub package_fq_name: FqName,
    pub relative_parent_class_name: Option<FqName>,
}

impl ResolvedImport {
    /// `resolvedParentClassId`.
    pub fn resolved_parent_class_id(&self) -> Option<ClassId> {
        self.relative_parent_class_name.map(|r| ClassId::new(self.package_fq_name, r, false))
    }

    /// `importedName` (`null` for star imports).
    pub fn imported_name(&self) -> Option<Name> {
        if self.is_all_under || self.imported_fq_name.is_root() {
            None
        } else {
            Some(self.imported_fq_name.short_name())
        }
    }
}

/// Resolved imports of one file (unresolvable directives are dropped, as non-`FirResolvedImport`s
/// are ignored by the importing scopes).
#[derive(Debug, Default)]
pub struct FileImports {
    pub imports: Vec<ResolvedImport>,
}

/// `findLongestExistingPackage`: (package, relative class name).
pub fn find_longest_existing_package(r: &Resolver, session: SessionId, fq_name: FqName) -> (FqName, Option<FqName>) {
    let segments = fq_name.segments();
    let mut current = fq_name;
    let mut prefix_size = segments.len();
    while !current.is_root() && prefix_size > 0 {
        if r.has_package(session, current) {
            break;
        }
        current = current.parent().expect("non-root");
        prefix_size -= 1;
    }
    if current == fq_name {
        return (current, None);
    }
    (current, Some(FqName::from_segments(segments[prefix_size..].iter().copied())))
}

/// `FirImportResolveTransformer.transformImport`.
pub fn resolve_import(r: &Resolver, session: SessionId, import_source: Source, fq_name: FqName, is_all_under: bool, alias: Option<Name>) -> Option<ResolvedImport> {
    if fq_name.is_root() {
        return None;
    }
    let parent = if is_all_under { fq_name } else { fq_name.parent().expect("non-root") };
    let (package_fq_name, relative_parent_class_name) = find_longest_existing_package(r, session, parent);
    Some(ResolvedImport { source: import_source, imported_fq_name: fq_name, is_all_under, alias, package_fq_name, relative_parent_class_name })
}

fn resolve_hir_import(r: &Resolver, session: SessionId, i: &Import) -> Option<ResolvedImport> {
    resolve_import(r, session, i.source, i.fq_name?, i.is_all_under, i.alias)
}

/// Resolved imports of a file (IMPORTS phase), computed on first use.
pub fn file_imports(r: &Resolver, session: SessionId, file_idx: u32) -> Arc<FileImports> {
    let s = r.session(session);
    let slot = &s.imports[file_idx as usize];
    if let Some(v) = slot.get() {
        return v.clone();
    }
    let file = s.file(file_idx);
    let imports = FileImports { imports: file.imports.iter().filter_map(|i| resolve_hir_import(r, session, i)).collect() };
    let _ = slot.set(Arc::new(imports));
    slot.get().expect("just set").clone()
}

// ----------------------------------------------------------------------------- checks

/// `resolveToPackageOrClass(symbolProvider, classId)`: `Err(classId)` is
/// `ConeUnresolvedParentInImport`.
fn resolve_class_or_error(r: &Resolver, session: SessionId, class_id: ClassId) -> Result<ClassSymbol, ClassId> {
    r.class_like(session, class_id).ok_or(class_id)
}

fn fully_expanded_class(r: &Resolver, session: SessionId, sym: ClassSymbol) -> Option<ClassSymbol> {
    if sym.data().like != ClassLikeKind::TypeAlias {
        return Some(sym);
    }
    let expanded = r.fully_expanded_type(session, r.alias_expansion(sym)?, &|a| r.alias_expansion(a));
    let c = r.class_like(session, expanded.class_id()?)?;
    (c.data().like != ClassLikeKind::TypeAlias).then_some(c)
}

fn is_singleton(r: &Resolver, sym: ClassSymbol) -> bool {
    matches!(r.class_kind(sym), Some(ClassKind::Object) | Some(ClassKind::EnumEntry))
}

enum ImportStatus {
    Ok,
    Invisible(CallableSymbol),
    CannotBeImported,
    Unresolved,
}

/// Declared members named `name` of `sym` followed by the members of its supertypes (an
/// approximation of `unsubstitutedScope` without overrides).
fn collect_members(r: &Resolver, session: SessionId, sym: ClassSymbol, name: Name, out: &mut Vec<CallableSymbol>, visited: &mut Vec<ClassSymbol>) {
    if visited.contains(&sym) {
        return;
    }
    visited.push(sym);
    if let Some(m) = crate::java::facade::class_members(sym) {
        if let Some(v) = m.callables.get(&name) {
            out.extend(v.iter().copied());
        }
        if let Some(v) = m.static_callables.get(&name) {
            out.extend(v.iter().copied());
        }
    }
    for st in r.supertypes(sym) {
        if let Some(c) = st.class_id().and_then(|c| r.class_like(session, c)) {
            if let Some(c) = fully_expanded_class(r, session, c) {
                collect_members(r, session, c, name, out, visited);
            }
        }
    }
}

fn is_static(r: &Resolver, c: CallableSymbol) -> bool {
    let d = c.data();
    if d.kind == CallableKind::EnumEntry {
        return true;
    }
    if let Some(st) = d.status.get() {
        return st.has(ktrs_sema::symbols::status_flags::STATIC);
    }
    match d.origin {
        ktrs_sema::symbols::Origin::Source { file, decl, .. } => {
            r.hir_file(file).decl(decl).modifiers.has(ktrs_sema::hir::Modifiers::STATIC)
        }
        _ => false,
    }
}

/// `getImportStatusOfCallableMembers`.
fn import_status_of_callable_members(r: &Resolver, session: SessionId, file: FileId, sym: ClassSymbol, name: Name) -> ImportStatus {
    let singleton = is_singleton(r, sym);
    let mut members = Vec::new();
    collect_members(r, session, sym, name, &mut members, &mut Vec::new());
    let applicable = |c: CallableSymbol| singleton || is_static(r, c);
    let mut last = None;
    for c in &members {
        if visibility::is_callable_visible_in_import(r, session, file, *c) && applicable(*c) {
            return ImportStatus::Ok;
        }
        last = Some(*c);
    }
    match last {
        Some(c) if applicable(c) => ImportStatus::Invisible(c),
        Some(_) => ImportStatus::CannotBeImported,
        None => ImportStatus::Unresolved,
    }
}

/// `INVISIBLE_REFERENCE(symbol, visibility, containing class)`.
fn invisible(r: &Resolver, session: SessionId, file: FileId, source: Source, symbol: crate::checkers::context::Sym) -> Diagnostic {
    Diagnostic::error(file, source, Positioning::ReferenceByQualified, "INVISIBLE_REFERENCE", crate::calls::diagnostics::invisible_reference_args(r, session, symbol))
}

/// `FirImportsChecker` + `FirUnresolvedInMiddleOfImportChecker` for one file.
pub fn check_imports(r: &Resolver, session: SessionId, file_idx: u32) -> Vec<Diagnostic> {
    let s = r.session(session);
    let file = s.file(file_idx);
    let fid = file.id;
    let mut out = Vec::new();
    let resolved = file_imports(r, session, file_idx);
    let mut by_source: FxHashMap<Source, &ResolvedImport> = FxHashMap::default();
    for i in &resolved.imports {
        by_source.insert(i.source, i);
    }
    for import in &file.imports {
        if !import.source.is_real() {
            continue;
        }
        let Some(fq_name) = import.fq_name else { continue };
        let ri = by_source.get(&import.source).copied();
        // FirUnresolvedInMiddleOfImportChecker
        if let Some(ri) = ri {
            if let Some(referenced) = ri.resolved_parent_class_id() {
                if let Err(parent_class_id) = resolve_class_or_error(r, session, referenced) {
                    if ri.is_all_under && is_enum_entry_class_id(r, session, parent_class_id) {
                        out.push(Diagnostic::error(
                            fid,
                            import.source,
                            Positioning::ImportLastName,
                            "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON",
                            vec![parent_class_id.short_name().to_string()],
                        ));
                    } else {
                        let mut index = if ri.is_all_under { 0u8 } else { 1u8 };
                        let mut current = parent_class_id.outer();
                        while let Some(c) = current {
                            if r.class_like(session, c).is_some() {
                                break;
                            }
                            current = c.outer();
                            index += 1;
                        }
                        let outermost = parent_class_id.relative().segments()[0];
                        out.push(Diagnostic::error(
                            fid,
                            import.source,
                            Positioning::ImportSegmentFromLast(index),
                            "UNRESOLVED_IMPORT",
                            vec![outermost.to_string()],
                        ));
                    }
                }
            }
        }
        // FirOptInImportsChecker: `import Marker` is fine, not `import Marker.Nested`.
        if let Some(parent) = ri.and_then(|i| i.resolved_parent_class_id()).and_then(|id| r.class_like(session, id)).and_then(|c| fully_expanded_class(r, session, c)) {
            let mut class = Some(parent);
            while let Some(c) = class {
                let marker = matches!(c.data().like, ClassLikeKind::Class(_)) && c.data().annotations.get().is_some_and(|a| a.iter().any(|a| a.class_id == ktrs_sema::class_id!("kotlin/RequiresOptIn")));
                if marker {
                    out.push(Diagnostic::error(fid, import.source, Positioning::Default, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN", vec![]));
                }
                class = c.class_id().outer().and_then(|o| r.class_like(session, o));
            }
        }
        // FirImportsChecker
        if import.is_all_under {
            match ri {
                Some(_) => check_all_under_from_object(r, session, fid, import, fq_name, &mut out),
                None => check_all_under_from_enum_entry(r, session, fid, import, fq_name, &mut out),
            }
        } else {
            check_can_be_imported(r, session, fid, import, fq_name, ri, &mut out);
        }
    }
    check_conflicting_imports(r, session, fid, &resolved.imports, &mut out);
    out
}

fn is_enum_entry_class_id(r: &Resolver, session: SessionId, class_id: ClassId) -> bool {
    let Some(enum_id) = class_id.outer() else { return false };
    let Some(e) = r.class_like(session, enum_id) else { return false };
    if r.class_kind(e) != Some(ClassKind::EnumClass) {
        return false;
    }
    crate::java::facade::class_members(e).is_some_and(|m| m.enum_entries.iter().any(|c| c.name() == class_id.short_name()))
}

fn check_all_under_from_enum_entry(r: &Resolver, session: SessionId, fid: FileId, import: &Import, fq_name: FqName, out: &mut Vec<Diagnostic>) {
    if fq_name.is_root() || fq_name.parent().is_some_and(|p| p.is_root()) {
        return;
    }
    let class_id = ClassId::new(fq_name.parent().expect("non-root").parent().unwrap_or(FqName::ROOT), FqName::ROOT.child(fq_name.parent().expect("non-root").short_name()), false);
    let Some(c) = r.class_like(session, class_id).and_then(|c| fully_expanded_class(r, session, c)) else { return };
    if r.class_kind(c) == Some(ClassKind::EnumClass)
        && crate::java::facade::class_members(c).is_some_and(|m| m.enum_entries.iter().any(|e| e.name() == fq_name.short_name()))
    {
        out.push(Diagnostic::error(fid, import.source, Positioning::ImportLastName, "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON", vec![c.class_id().short_name().to_string()]));
    }
}

fn check_all_under_from_object(r: &Resolver, session: SessionId, fid: FileId, import: &Import, fq_name: FqName, out: &mut Vec<Diagnostic>) {
    let (package, relative) = find_longest_existing_package(r, session, fq_name);
    let Some(relative) = relative else { return };
    let Some(class_like) = r.class_like(session, ClassId::new(package, relative, false)) else { return };
    if let Some(c) = fully_expanded_class(r, session, class_like) {
        if matches!(r.class_kind(c), Some(ClassKind::Object)) {
            out.push(Diagnostic::error(fid, import.source, Positioning::ImportLastName, "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON", vec![c.class_id().short_name().to_string()]));
        }
    }
    if !visibility::is_class_visible_in_import(r, session, fid, class_like) {
        out.push(Diagnostic { positioning: Positioning::ImportSegmentFromLast(0), ..invisible(r, session, fid, import.source, crate::checkers::context::Sym::Class(class_like)) });
    }
}

fn check_can_be_imported(r: &Resolver, session: SessionId, fid: FileId, import: &Import, fq_name: FqName, ri: Option<&ResolvedImport>, out: &mut Vec<Diagnostic>) {
    let imported_name = fq_name.short_name();
    if imported_name.is_special() || imported_name.as_str().is_empty() {
        return;
    }
    if let Some(parent_class_id) = ri.and_then(|i| i.resolved_parent_class_id()) {
        let Some(parent_like) = r.class_like(session, parent_class_id) else { return };
        let Some(parent_class) = fully_expanded_class(r, session, parent_like) else { return };
        if parent_like.data().like == ClassLikeKind::TypeAlias && !visibility::is_class_visible_in_import(r, session, fid, parent_like) {
            out.push(Diagnostic { positioning: Positioning::ImportSegmentFromLast(1), ..invisible(r, session, fid, import.source, crate::checkers::context::Sym::Class(parent_like)) });
        }
        let mut depth = 1u8;
        let mut cur = Some(parent_class);
        while let Some(c) = cur {
            if !visibility::is_class_visible_in_import(r, session, fid, c) {
                out.push(Diagnostic { positioning: Positioning::ImportSegmentFromLast(depth), ..invisible(r, session, fid, import.source, crate::checkers::context::Sym::Class(c)) });
            }
            cur = c.class_id().outer().and_then(|o| r.class_like(session, o)).and_then(|o| fully_expanded_class(r, session, o));
            depth += 1;
        }
        match import_status_of_callable_members(r, session, fid, parent_class, imported_name) {
            ImportStatus::Ok => {
                if parent_like.data().like == ClassLikeKind::TypeAlias {
                    let f = crate::checkers::factory::choose_deprecation_factory("TYPEALIAS_AS_CALLABLE_QUALIFIER_IN_IMPORT", r.language(session));
                    out.push(Diagnostic {
                        file: fid,
                        source: import.source,
                        positioning: Positioning::Strategy(f.positioning),
                        factory: f.name,
                        args: vec![parent_like.class_id().short_name().to_string(), parent_class.class_id().short_name().to_string()],
                        severity: f.default_severity(),
                    });
                }
            }
            ImportStatus::Invisible(c) => {
                out.push(Diagnostic { positioning: Positioning::ImportSegmentFromLast(0), ..invisible(r, session, fid, import.source, crate::checkers::context::Sym::Callable(c)) });
            }
            status => {
                if r.class_like(session, parent_class.class_id().nested(imported_name)).is_some() {
                    return;
                }
                let (factory, arg) = match status {
                    ImportStatus::Unresolved => ("UNRESOLVED_IMPORT", imported_name.to_string()),
                    _ => ("CANNOT_BE_IMPORTED", imported_name.to_string()),
                };
                out.push(Diagnostic::error(fid, import.source, Positioning::ImportLastName, factory, vec![arg]));
            }
        }
        return;
    }
    let mut resolved: Option<crate::checkers::context::Sym> = None;
    if let Some(c) = r.class_like(session, ClassId::new(fq_name.parent().expect("non-root"), FqName::ROOT.child(imported_name), false)) {
        if visibility::is_class_visible_in_import(r, session, fid, c) {
            return;
        }
        resolved = Some(crate::checkers::context::Sym::Class(c));
    }
    let mut callables = crate::providers::Callables::new();
    r.top_level_callables(session, fq_name.parent().expect("non-root"), imported_name, &mut callables);
    for c in &callables {
        if visibility::is_callable_visible_in_import(r, session, fid, *c) {
            return;
        }
        if resolved.is_none() {
            resolved = Some(crate::checkers::context::Sym::Callable(*c));
        }
    }
    if let Some(symbol) = resolved {
        out.push(Diagnostic { positioning: Positioning::ImportSegmentFromLast(0), ..invisible(r, session, fid, import.source, symbol) });
        return;
    }
    if r.has_package(session, fq_name) {
        out.push(Diagnostic::error(fid, import.source, Positioning::ImportLastName, "PACKAGE_CANNOT_BE_IMPORTED", vec![]));
    } else {
        out.push(Diagnostic::error(fid, import.source, Positioning::ImportLastName, "UNRESOLVED_IMPORT", vec![imported_name.to_string()]));
    }
}

/// `FirResolvedImport.resolvesToClass`.
fn resolves_to_class(r: &Resolver, session: SessionId, i: &ResolvedImport) -> bool {
    let class_id = match i.resolved_parent_class_id() {
        Some(parent) => {
            if i.is_all_under {
                return true;
            }
            let (Some(rel), Some(name)) = (i.relative_parent_class_name, i.imported_name()) else { return false };
            ClassId::new(parent.package(), rel.child(name), false)
        }
        None => {
            if i.imported_fq_name.is_root() {
                return false;
            }
            ClassId::new(i.imported_fq_name.parent().expect("non-root"), FqName::ROOT.child(i.imported_fq_name.short_name()), false)
        }
    };
    r.class_like(session, class_id).and_then(|c| fully_expanded_class(r, session, c)).is_some()
}

fn check_conflicting_imports(r: &Resolver, session: SessionId, fid: FileId, imports: &[ResolvedImport], out: &mut Vec<Diagnostic>) {
    let mut groups: Vec<(Name, Vec<&ResolvedImport>)> = Vec::new();
    for i in imports {
        if i.is_all_under || !i.source.is_real() {
            continue;
        }
        let Some(name) = i.imported_name() else { continue };
        if name.is_special() || name.as_str().is_empty() || !resolves_to_class(r, session, i) {
            continue;
        }
        let key = i.alias.unwrap_or(name);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(i),
            None => groups.push((key, vec![i])),
        }
    }
    for (_, v) in groups {
        if v.len() > 1 {
            for i in v {
                out.push(Diagnostic::error(fid, i.source, Positioning::ImportAlias, "CONFLICTING_IMPORT", vec![i.imported_name().expect("simple import").to_string()]));
            }
        }
    }
}
