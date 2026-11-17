//! Importing scopes.
//!
//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! {FirAbstractImportingScope, FirAbstractSimpleImportingScope, FirAbstractStarImportingScope,
//! FirExplicitSimpleImportingScope, FirExplicitStarImportingScope,
//! FirSingleLevelDefaultStarImportingScope, FirDefaultStarImportingScope, FirPackageMemberScope,
//! DefaultImportPriority}.kt, compiler/fir/resolve/src/org/jetbrains/kotlin/fir/scopes/
//! {ImportingScopes.kt, impl/FirDefaultSimpleImportingScope.kt},
//! core/compiler.common/src/org/jetbrains/kotlin/resolve/DefaultImportsProvider.kt and
//! compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/resolve/FirJvmDefaultImportsProvider.kt from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::hir::{ClassKind, Source};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassLikeKind, ClassSymbol, SessionId};

use crate::phases::imports::{file_imports, resolve_import, ResolvedImport};
use crate::providers::Callables;
use crate::session::Resolver;

use super::{FileScopes, Scope};

/// `DefaultImportsProvider.defaultImports` (`getDefaultImports`, star part, HIGH priority) plus
/// `kotlin.jvm.*` of `FirJvmDefaultImportsProvider.platformSpecificDefaultImports`.
pub const DEFAULT_STAR_IMPORTS_HIGH: [&str; 9] = [
    "kotlin",
    "kotlin.annotation",
    "kotlin.collections",
    "kotlin.ranges",
    "kotlin.sequences",
    "kotlin.text",
    "kotlin.io",
    "kotlin.comparisons",
    "kotlin.jvm",
];

/// `FirJvmDefaultImportsProvider.defaultLowPriorityImports`.
pub const DEFAULT_STAR_IMPORTS_LOW: [&str; 1] = ["java.lang"];

/// `FirJvmDefaultImportsProvider.platformSpecificDefaultImports`, explicit part: every top-level
/// classifier of `StandardClassIds.builtInsPackagesWithDefaultNamedImport` in the compiler's
/// bundled built-ins (`FirFallbackBuiltinSymbolProvider.builtInsPackageFragments`), as read from
/// the `.kotlin_builtins` files of kotlin-stdlib 2.4.
pub const DEFAULT_SIMPLE_IMPORTS: [(&str, &[&str]); 4] = [
    (
        "kotlin",
        &[
            "Annotation", "Any", "Array", "Boolean", "BooleanArray", "Byte", "ByteArray", "Char", "CharArray", "CharSequence", "Cloneable",
            "Comparable", "ContextFunctionTypeParams", "Deprecated", "DeprecatedSinceKotlin", "DeprecationLevel", "Double", "DoubleArray",
            "DslMarker", "Enum", "EqualityBound", "ExperimentalStdlibApi", "ExperimentalSubclassOptIn", "ExtensionFunctionType", "Float",
            "FloatArray", "Function", "IgnorableReturnValue", "Int", "IntArray", "Long", "LongArray", "MustUseReturnValues", "Nothing",
            "Number", "OptIn", "ParameterName", "PublishedApi", "ReplaceWith", "RequiresOptIn", "Short", "ShortArray", "SinceKotlin",
            "String", "SubclassOptInRequired", "Suppress", "Throwable", "Unit", "UnsafeVariance", "WasExperimental",
        ],
    ),
    (
        "kotlin.collections",
        &[
            "BooleanIterator", "ByteIterator", "CharIterator", "Collection", "DoubleIterator", "FloatIterator", "IntIterator", "Iterable",
            "Iterator", "List", "ListIterator", "LongIterator", "Map", "MutableCollection", "MutableIterable", "MutableIterator",
            "MutableList", "MutableListIterator", "MutableMap", "MutableSet", "Set", "ShortIterator",
        ],
    ),
    (
        "kotlin.ranges",
        &[
            "CharProgression", "CharProgressionIterator", "CharRange", "ClosedRange", "IntProgression", "IntProgressionIterator", "IntRange",
            "LongProgression", "LongProgressionIterator", "LongRange", "OpenEndRange",
        ],
    ),
    ("kotlin.annotation", &["AnnotationRetention", "AnnotationTarget", "MustBeDocumented", "Repeatable", "Retention", "Target"]),
];

/// `FirAbstractSimpleImportingScope` (explicit or default simple imports).
pub struct SimpleImportingScope {
    /// `simpleImports`: alias or imported name -> imports.
    pub simple_imports: FxHashMap<Name, Vec<ResolvedImport>>,
}

/// `FirAbstractStarImportingScope` (explicit or one level of default star imports).
pub struct StarImportingScope {
    pub star_imports: Vec<ResolvedImport>,
    pub excluded_import_names: Arc<FxHashSet<FqName>>,
}

impl StarImportingScope {
    fn is_excluded(&self, import: &ResolvedImport, name: Name) -> bool {
        !self.excluded_import_names.is_empty() && self.excluded_import_names.contains(&import.imported_fq_name.child(name))
    }
}

/// Session-wide default importing scopes (cached in `ScopeSession` upstream).
pub struct DefaultImportingScopes {
    pub star_high: Arc<StarImportingScope>,
    pub star_low: Arc<StarImportingScope>,
    pub simple_high: Arc<SimpleImportingScope>,
    pub simple_low: Arc<SimpleImportingScope>,
    /// Unresolved default simple imports (to rebuild with exclusions).
    simple_high_imports: Vec<ResolvedImport>,
}

fn star_import(fq: FqName) -> ResolvedImport {
    ResolvedImport {
        source: Source::NONE,
        imported_fq_name: fq,
        is_all_under: true,
        alias: None,
        package_fq_name: fq,
        relative_parent_class_name: None,
    }
}

fn default_star(names: &[&str], excluded: Arc<FxHashSet<FqName>>) -> Arc<StarImportingScope> {
    Arc::new(StarImportingScope { star_imports: names.iter().map(|n| star_import(FqName::parse(n))).collect(), excluded_import_names: excluded })
}

fn group_simple(imports: impl IntoIterator<Item = ResolvedImport>) -> SimpleImportingScope {
    let mut simple_imports: FxHashMap<Name, Vec<ResolvedImport>> = FxHashMap::default();
    for i in imports {
        let Some(name) = i.imported_name() else { continue };
        simple_imports.entry(i.alias.unwrap_or(name)).or_default().push(i);
    }
    SimpleImportingScope { simple_imports }
}

pub fn default_importing_scopes(r: &Resolver, session: SessionId) -> Arc<DefaultImportingScopes> {
    let s = r.session(session);
    if let Some(d) = s.default_scopes.get() {
        return d.clone();
    }
    let simple_high_imports: Vec<ResolvedImport> = DEFAULT_SIMPLE_IMPORTS
        .iter()
        .flat_map(|(pkg, names)| names.iter().map(move |n| FqName::parse(pkg).child(Name::new(n))))
        .filter_map(|fq| resolve_import(r, session, Source::NONE, fq, false, None))
        .collect();
    let none = Arc::new(FxHashSet::default());
    let d = DefaultImportingScopes {
        star_high: default_star(&DEFAULT_STAR_IMPORTS_HIGH, none.clone()),
        star_low: default_star(&DEFAULT_STAR_IMPORTS_LOW, none),
        simple_high: Arc::new(group_simple(simple_high_imports.iter().cloned())),
        simple_low: Arc::new(SimpleImportingScope { simple_imports: FxHashMap::default() }),
        simple_high_imports,
    };
    let _ = s.default_scopes.set(Arc::new(d));
    s.default_scopes.get().expect("just set").clone()
}

/// `createImportingScopes(file)`: scopes innermost first (the order `FirTypeResolveTransformer`
/// iterates them).
pub fn file_scopes(r: &Resolver, session: SessionId, file_idx: u32) -> Arc<FileScopes> {
    let s = r.session(session);
    let slot = &s.file_scopes[file_idx as usize];
    if let Some(v) = slot.get() {
        return v.clone();
    }
    let file = s.file(file_idx);
    let imports = file_imports(r, session, file_idx);
    let excluded: FxHashSet<FqName> = imports.imports.iter().filter(|i| i.alias.is_some()).map(|i| i.imported_fq_name).collect();
    let excluded_names_in_package: Vec<Name> =
        excluded.iter().filter(|fq| fq.parent() == Some(file.package)).map(|fq| fq.short_name()).collect();
    let defaults = default_importing_scopes(r, session);
    let (star_high, star_low, simple_high, simple_low) = if excluded.is_empty() {
        (defaults.star_high.clone(), defaults.star_low.clone(), defaults.simple_high.clone(), defaults.simple_low.clone())
    } else {
        let ex = Arc::new(excluded.clone());
        (
            default_star(&DEFAULT_STAR_IMPORTS_HIGH, ex.clone()),
            default_star(&DEFAULT_STAR_IMPORTS_LOW, ex),
            Arc::new(group_simple(defaults.simple_high_imports.iter().filter(|i| !excluded.contains(&i.imported_fq_name)).cloned())),
            defaults.simple_low.clone(),
        )
    };
    let explicit_star = Arc::new(StarImportingScope {
        star_imports: imports.imports.iter().filter(|i| i.is_all_under).cloned().collect(),
        excluded_import_names: Arc::new(excluded),
    });
    let explicit_simple = Arc::new(group_simple(imports.imports.iter().filter(|i| !i.is_all_under).cloned()));
    // `computeImportingScopes` builds them outermost first; `scopes.asReversed()` is used for lookups.
    let outermost_first = vec![
        Scope::DefaultStarImporting(star_high, star_low),
        Scope::ExplicitStarImporting(explicit_star),
        Scope::DefaultSimpleImporting(simple_low),
        Scope::DefaultSimpleImporting(simple_high),
        Scope::PackageMember { package: file.package, excluded: excluded_names_in_package.into() },
        Scope::ExplicitSimpleImporting(explicit_simple),
    ];
    let scopes = FileScopes { scopes: outermost_first.into_iter().rev().collect() };
    let _ = slot.set(Arc::new(scopes));
    slot.get().expect("just set").clone()
}

/// `processClassifiersFromImportsByName`.
fn process_classifiers_from_imports(
    r: &Resolver,
    session: SessionId,
    name: Option<Name>,
    imports: &[ResolvedImport],
    is_excluded: &dyn Fn(&ResolvedImport, Name) -> bool,
    f: &mut dyn FnMut(ClassSymbol),
) {
    for import in imports {
        let Some(imported_name) = name.or_else(|| import.imported_name()) else { continue };
        if is_excluded(import, imported_name) {
            continue;
        }
        let class_id = match import.resolved_parent_class_id() {
            Some(parent) => parent.nested(imported_name),
            None => ClassId::top_level(import.package_fq_name, imported_name),
        };
        if let Some(sym) = r.class_like(session, class_id) {
            f(sym);
        }
    }
}

impl SimpleImportingScope {
    pub fn process_classifiers_by_name(&self, r: &Resolver, session: SessionId, name: Name, f: &mut dyn FnMut(ClassSymbol)) {
        let Some(imports) = self.simple_imports.get(&name) else { return };
        process_classifiers_from_imports(r, session, None, imports, &|_, _| false, f);
    }

    pub fn process_callables_by_name(&self, r: &Resolver, session: SessionId, scope_session: Option<&'static crate::member_scopes::ScopeSession>, name: Name, f: &mut dyn FnMut(CallableSymbol, Option<ClassSymbol>)) {
        let Some(imports) = self.simple_imports.get(&name) else { return };
        process_callables_from_imports(r, session, scope_session, None, imports, &|_, _| false, f);
    }
}

impl StarImportingScope {
    pub fn process_classifiers_by_name(&self, r: &Resolver, session: SessionId, name: Name, f: &mut dyn FnMut(ClassSymbol)) {
        if (!name.is_special() && name.as_str().is_empty()) || self.star_imports.is_empty() {
            return;
        }
        process_classifiers_from_imports(r, session, Some(name), &self.star_imports, &|i, n| self.is_excluded(i, n), f);
    }

    pub fn process_callables_by_name(&self, r: &Resolver, session: SessionId, scope_session: Option<&'static crate::member_scopes::ScopeSession>, name: Name, f: &mut dyn FnMut(CallableSymbol, Option<ClassSymbol>)) {
        process_callables_from_imports(r, session, scope_session, Some(name), &self.star_imports, &|i, n| self.is_excluded(i, n), f);
    }
}

/// `processCallablesFromImportsByName` (functions and properties together). Members of an
/// imported object come from its use-site member scope (`getStaticsScope` of an object; inherited
/// members included), statics of Java classes from their static scope (inherited statics
/// included), statics of other classes from their declared members. Instead of the imported copies
/// of `buildImportedVersion`, `f` gets the class a member of an object or a static was imported
/// through (`importedFromObjectOrStaticData.objectClassId`; enum entries get no copy).
fn process_callables_from_imports(
    r: &Resolver,
    session: SessionId,
    scope_session: Option<&'static crate::member_scopes::ScopeSession>,
    name: Option<Name>,
    imports: &[ResolvedImport],
    is_excluded: &dyn Fn(&ResolvedImport, Name) -> bool,
    f: &mut dyn FnMut(CallableSymbol, Option<ClassSymbol>),
) {
    let is_static = |c: CallableSymbol| c.data().status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::STATIC));
    for import in imports {
        let Some(imported_name) = name.or_else(|| import.imported_name()) else { continue };
        if is_excluded(import, imported_name) {
            continue;
        }
        if let Some(parent) = import.resolved_parent_class_id() {
            // `getStaticsScope` of a type alias is that of its fully expanded class
            // (`import pkg.Alias.*` of enum entries, KT-76746).
            if let Some(owner) = r.class_like(session, parent).and_then(|c| fully_expanded_class(r, session, c)) {
                let is_object = r.class_kind(owner) == Some(ClassKind::Object);
                let mut imported = |c: CallableSymbol| {
                    let copied = (is_object || is_static(c)) && c.kind() != ktrs_sema::symbols::CallableKind::EnumEntry;
                    f(c, copied.then_some(owner))
                };
                if let (true, Some(ss)) = (is_object, scope_session) {
                    let scope = ss.unsubstituted_scope(owner);
                    scope.process_functions_by_name(imported_name, &mut imported);
                    scope.process_properties_by_name(imported_name, &mut imported);
                    continue;
                }
                // `getStaticsScope` of a Java class: its statics and those it inherits
                // (`import pkg.Sub.CONSTANT` of a constant declared in a superclass).
                if let (true, Some(ss)) = (owner.data().origin.is_java(), scope_session) {
                    if let Some(scope) = ss.static_callable_member_scope(owner) {
                        scope.process_functions_by_name(imported_name, &mut imported);
                        scope.process_properties_by_name(imported_name, &mut imported);
                        continue;
                    }
                }
                if let Some(members) = crate::java::facade::class_members(owner) {
                    if let Some(v) = members.static_callables.get(&imported_name) {
                        v.iter().copied().for_each(&mut imported);
                    }
                    if let Some(v) = members.callables.get(&imported_name) {
                        for c in v {
                            if is_object || is_static(*c) || c.kind() == ktrs_sema::symbols::CallableKind::EnumEntry {
                                imported(*c);
                            }
                        }
                    }
                    continue;
                }
            }
        }
        if imported_name.is_special() || !imported_name.as_str().is_empty() {
            let mut out = Callables::new();
            r.top_level_callables(session, import.package_fq_name, imported_name, &mut out);
            out.into_iter().for_each(|c| f(c, None));
        }
    }
}

/// `fullyExpandedClass(session)`: a class itself, the class a type alias expands to.
fn fully_expanded_class(r: &Resolver, session: SessionId, c: ClassSymbol) -> Option<ClassSymbol> {
    if c.data().like != ClassLikeKind::TypeAlias {
        return Some(c);
    }
    let expanded = r.fully_expanded_type(session, r.alias_expansion(c)?, &|a| r.alias_expansion(a));
    r.class_like(session, expanded.class_id()?).filter(|e| e.data().like != ClassLikeKind::TypeAlias)
}

/// `FirSingleLevelDefaultStarImportingScope.processFunctionsByName/processPropertiesByName`.
pub fn process_default_star_callables(r: &Resolver, session: SessionId, scope: &StarImportingScope, name: Name, f: &mut dyn FnMut(CallableSymbol)) {
    if !name.is_special() && name.as_str().is_empty() {
        return;
    }
    for import in &scope.star_imports {
        if scope.is_excluded(import, name) {
            continue;
        }
        let mut out = Callables::new();
        r.top_level_callables(session, import.package_fq_name, name, &mut out);
        out.into_iter().for_each(&mut *f);
    }
}
