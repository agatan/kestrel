//! Port of `compiler/java-direct/src/org/jetbrains/kotlin/java/direct/resolution/{JavaScopeContext.kt,
//! JavaScopeResolver.kt,JavaTypeResolver.kt,JavaInheritedClassResolver.kt}` and of the name lookup
//! of `util/ConstantEvaluator.kt` from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust;
//! classes are identified by `ClassId` and probed through [`Env`].

use std::sync::Arc;

use ktrs_sema::name::{ClassId, FqName, Name};
use rustc_hash::FxHashSet;

use super::{constant, supertype_refs, ParsedFile, SourceClassRef, SupertypeRef};
use crate::env::Env;
use crate::error::Result;
use crate::model::*;
use crate::session::JavaModelSession;
use crate::syntax::ast::{Expr, TypeAst, TypeDecl, TypeDeclKind, TypeParameterAst};

/// `JavaResolutionContext` = file context + `JavaScopeContext`.
#[derive(Clone)]
pub(crate) struct Scope {
    pub file: Arc<ParsedFile>,
    pub containing: Option<ClassId>,
    /// HIGH priority type parameters (own, and non-static outer classes'); later shadow earlier.
    pub own_type_parameters: Vec<(Name, JavaTypeParameterRef)>,
    /// LOW priority type parameters of outer classes seen from static nested classes (a PSI parity
    /// quirk java-direct keeps, KT-87797).
    pub inherited_type_parameters: Vec<(Name, JavaTypeParameterRef)>,
}

fn effectively_static_nested(decl: &TypeDecl) -> bool {
    decl.modifiers.has(crate::syntax::ast::modifier::STATIC)
        || matches!(
            decl.kind,
            TypeDeclKind::Interface
                | TypeDeclKind::Annotation
                | TypeDeclKind::Enum
                | TypeDeclKind::Record
        )
}

impl Scope {
    pub fn file_scope(file: Arc<ParsedFile>) -> Scope {
        Scope {
            file,
            containing: None,
            own_type_parameters: Vec::new(),
            inherited_type_parameters: Vec::new(),
        }
    }

    fn type_parameter_refs(
        owner_id: ClassId,
        tps: &[TypeParameterAst],
    ) -> impl Iterator<Item = (Name, JavaTypeParameterRef)> + '_ {
        tps.iter().map(move |tp| {
            (
                tp.name.name,
                JavaTypeParameterRef {
                    owner: TypeParameterOwner::Class(owner_id),
                    name: tp.name.name,
                },
            )
        })
    }

    /// `JavaClassOverAst.resolutionContext`: the context the class was created in.
    pub fn class_resolution_scope(r: &SourceClassRef) -> Scope {
        match r.outer() {
            None => Scope::file_scope(r.file.clone()),
            Some(outer) => {
                let outer_decl = outer.decl();
                let mut scope = Scope::class_resolution_scope(&outer);
                scope.containing = Some(outer.id);
                let refs = Scope::type_parameter_refs(outer.id, &outer_decl.type_parameters);
                if effectively_static_nested(r.decl()) {
                    scope.inherited_type_parameters.extend(refs);
                } else {
                    scope.own_type_parameters.extend(refs);
                }
                scope
            }
        }
    }

    /// `JavaClassOverAst.memberResolutionContext`.
    pub fn member_scope(r: &SourceClassRef) -> Scope {
        let mut scope = Scope::class_resolution_scope(r);
        scope.containing = Some(r.id);
        scope
            .own_type_parameters
            .extend(Scope::type_parameter_refs(r.id, &r.decl().type_parameters));
        scope
    }

    /// Where `extends`/`implements`/`permits` clauses are resolved. Deviation from java-direct,
    /// which uses the member scope: like javac (and PSI), a class's own member types, declared or
    /// inherited, are not in scope in its own supertype clauses (e.g. JDK's
    /// `Nodes.InternalNodeSpliterator.OfInt extends OfPrimitive<...>` denotes the enclosing
    /// class's `OfPrimitive`, not the inherited `Spliterator.OfPrimitive`).
    pub fn supertype_scope(r: &SourceClassRef) -> Scope {
        let mut scope = Scope::class_resolution_scope(r);
        scope
            .own_type_parameters
            .extend(Scope::type_parameter_refs(r.id, &r.decl().type_parameters));
        scope
    }

    pub fn with_own_type_parameters(
        &self,
        tps: &[TypeParameterAst],
        owner: TypeParameterOwner,
    ) -> Scope {
        let mut scope = self.clone();
        scope.own_type_parameters.extend(tps.iter().map(|tp| {
            (
                tp.name.name,
                JavaTypeParameterRef {
                    owner,
                    name: tp.name.name,
                },
            )
        }));
        scope
    }

    fn package(&self) -> FqName {
        self.file.package
    }

    fn find_type_parameter(&self, name: Name) -> Option<JavaTypeParameterRef> {
        self.own_type_parameters
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, r)| *r)
    }

    fn find_inherited_type_parameter(&self, name: Name) -> Option<JavaTypeParameterRef> {
        self.inherited_type_parameters
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, r)| *r)
    }
}

/// `JavaClassifierTypeOverAst.computeClassifier`.
pub(crate) fn resolve_classifier(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[Name],
) -> Result<Option<JavaClassifier>> {
    if let [name] = parts {
        if let Some(tp) = scope.find_type_parameter(*name) {
            return Ok(Some(JavaClassifier::TypeParameter(tp)));
        }
        if let Some(id) = resolve_local(s, scope, *name, true)? {
            return Ok(Some(JavaClassifier::Class(id)));
        }
        if let Some(tp) = scope.find_inherited_type_parameter(*name) {
            return Ok(Some(JavaClassifier::TypeParameter(tp)));
        }
        return Ok(resolve_imported(s, scope, *name, true)?.map(JavaClassifier::Class));
    }
    Ok(resolve(s, scope, parts)?.map(JavaClassifier::Class))
}

/// `resolve(name)`: a type name to a class id.
pub(crate) fn resolve(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[Name],
) -> Result<Option<ClassId>> {
    resolve_with(s, scope, parts, true)
}

fn resolve_with(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[Name],
    full: bool,
) -> Result<Option<ClassId>> {
    match parts {
        [] => Ok(None),
        [name] => simple_name(s, scope, *name, full),
        _ => qualified_name(s, scope, parts, full),
    }
}

/// `resolveSimpleNameToClassIdImpl`: the JLS 6.4.1 shadowing ladder.
fn simple_name(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
    full: bool,
) -> Result<Option<ClassId>> {
    if let Some(id) = resolve_local(s, scope, name, full)? {
        return Ok(Some(id));
    }
    resolve_imported(s, scope, name, full)
}

/// Steps 1-2: member types of the enclosing classes (declared, then inherited, level by level),
/// then same-file top-level types.
fn resolve_local(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
    full: bool,
) -> Result<Option<ClassId>> {
    let mut current = scope.containing;
    while let Some(c) = current {
        let declared = c.nested(name);
        if s.class_exists(declared)? {
            return Ok(Some(declared));
        }
        if full {
            if let Some(id) = inherited_member_type(s, scope, name, c)? {
                return Ok(Some(id));
            }
        }
        current = c.outer();
    }
    if scope.file.top_level_type(name).is_some() {
        let id = ClassId::top_level(scope.package(), name);
        if s.class_exists(id)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Steps 3-9: single-type imports, single-static imports, same package, `java.lang`, on-demand
/// imports, module imports, static on-demand imports.
fn resolve_imported(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
    full: bool,
) -> Result<Option<ClassId>> {
    let imports = &scope.file.imports;
    if let Some(fq) = imports.simple.get(&name) {
        if let Some(id) = resolve_as_class_id(s, *fq)? {
            return Ok(Some(id));
        }
    }
    if let Some(fq) = imports.static_single.get(&name) {
        if let Some(id) = resolve_as_class_id(s, *fq)? {
            return Ok(Some(id));
        }
    }
    let same_package = ClassId::top_level(scope.package(), name);
    if s.class_exists(same_package)? {
        return Ok(Some(same_package));
    }
    let java_lang = ClassId::top_level(FqName::parse("java.lang"), name);
    if s.class_exists(java_lang)? {
        return Ok(Some(java_lang));
    }
    let mut found: Option<ClassId> = None;
    for &star in &imports.type_star {
        let candidate = ClassId::top_level(star, name);
        let hit = if s.class_exists(candidate)? && is_importable(s, scope, candidate)? {
            Some(candidate)
        } else {
            // `import a.D.*` where `a.D` is a class.
            match resolve_as_class_id(s, star)? {
                Some(outer)
                    if s.class_exists(outer.nested(name))?
                        && is_importable(s, scope, outer.nested(name))? =>
                {
                    Some(outer.nested(name))
                }
                _ => None,
            }
        };
        if let Some(h) = hit {
            if found.is_some_and(|f| f != h) {
                found = None;
                break; // ambiguous
            }
            found = Some(h);
        }
    }
    if found.is_some() {
        return Ok(found);
    }
    let mut found: Option<ClassId> = None;
    'modules: for module in &imports.modules {
        for package in s.module_packages(module) {
            let candidate = ClassId::top_level(package, name);
            if s.class_exists(candidate)? && is_importable(s, scope, candidate)? {
                if found.is_some_and(|f| f != candidate) {
                    found = None;
                    break 'modules;
                }
                found = Some(candidate);
            }
        }
    }
    if found.is_some() {
        return Ok(found);
    }
    let mut found: Option<ClassId> = None;
    for &outer_fq in &imports.static_star {
        let Some(outer) = resolve_as_class_id(s, outer_fq)? else {
            continue;
        };
        let declared = outer.nested(name);
        // Static members include inherited member types (JLS 7.5.4), e.g. javac's
        // `import static ...UninitializedType.*` bringing `PoolConstant.LoadableConstant`.
        // Deviation from java-direct, which only probes declared ones.
        let nested = if s.class_exists(declared)? {
            declared
        } else if full {
            match inherited_member_type(s, scope, name, outer)? {
                Some(id) => id,
                None => continue,
            }
        } else {
            continue;
        };
        if is_importable(s, scope, nested)? {
            if !full {
                return Ok(Some(nested));
            }
            if found.is_some_and(|f| f != nested) {
                return Ok(None);
            }
            found = Some(nested);
        }
    }
    Ok(found)
}

/// On-demand imports only import accessible types (JLS 7.5.2): an inaccessible same-named class
/// (e.g. package-private `java.io.FileSystem` next to `java.nio.file.FileSystem`) is no ambiguity.
/// Deviation from java-direct, which probes existence only.
fn is_importable(s: &JavaModelSession, scope: &Scope, id: ClassId) -> Result<bool> {
    let Some(shape) = s.class_shape(id)? else {
        return Ok(true);
    };
    Ok(match shape.visibility {
        JavaVisibility::Public => true,
        JavaVisibility::Private => false,
        _ => id.package() == scope.package(),
    })
}

/// `resolveQualifiedNameToClassIdFromParts` (JLS 6.5.4/6.5.5): leftmost type, then member types.
fn qualified_name(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[Name],
    full: bool,
) -> Result<Option<ClassId>> {
    let mut leftmost = simple_name(s, scope, parts[0], full)?;
    let mut next = 1;
    while leftmost.is_none() && next < parts.len() {
        let candidate = ClassId::top_level(
            FqName::from_segments(parts[..next].iter().copied()),
            parts[next],
        );
        if s.class_exists(candidate)? {
            leftmost = Some(candidate);
        }
        next += 1;
    }
    let Some(mut outer) = leftmost else {
        return Ok(None);
    };
    while next < parts.len() {
        let declared = outer.nested(parts[next]);
        outer = if s.class_exists(declared)? {
            declared
        } else if full {
            match inherited_member_type(s, scope, parts[next], outer)? {
                Some(id) => id,
                None => return Ok(None),
            }
        } else {
            return Ok(None);
        };
        next += 1;
    }
    Ok(Some(outer))
}

/// `resolveAsClassId`: tries every package/class split, longest package first.
pub(crate) fn resolve_as_class_id(s: &JavaModelSession, fq: FqName) -> Result<Option<ClassId>> {
    if fq.is_root() {
        return Ok(None);
    }
    let segments = fq.segments();
    for class_start in (0..segments.len()).rev() {
        let id = ClassId::new(
            FqName::from_segments(segments[..class_start].iter().copied()),
            FqName::from_segments(segments[class_start..].iter().copied()),
            false,
        );
        if s.class_exists(id)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn type_ast_names(t: &TypeAst) -> Option<Vec<Name>> {
    match t {
        TypeAst::Class { parts, .. } => Some(parts.iter().map(|p| p.name.name).collect()),
        _ => None,
    }
}

/// `resolveInheritedInnerClassToClassId`: a member type named `name` inherited by `containing`.
/// The containing class's own supertypes are resolved from their written names (without the
/// inherited lookup, so that a class's supertypes can be resolved in its own scope), the rest of
/// the hierarchy through resolved supertypes.
pub(crate) fn inherited_member_type(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
    containing: ClassId,
) -> Result<Option<ClassId>> {
    let mut initial = Vec::new();
    // Deviation from java-direct, which always re-resolves a source class's supertypes from their
    // written names without the inherited lookup (missing e.g. a superclass that is itself an
    // inherited member type): resolved supertypes are used unless they are being computed.
    let resolved = s.supertypes(containing)?;
    if let Some(sts) = resolved {
        initial.extend(sts.iter().filter_map(|t| match t.classifier {
            JavaClassifier::Class(id) => Some(id),
            _ => None,
        }));
    } else if let Some(r) = s.source_class(containing)? {
        let class_scope = Scope::class_resolution_scope(&r);
        for st in supertype_refs(r.decl()) {
            match st {
                SupertypeRef::Implicit(id) => initial.push(id),
                SupertypeRef::Written(t) => {
                    if let Some(parts) = type_ast_names(t) {
                        if let Some(id) = resolve_with(s, &class_scope, &parts, false)? {
                            initial.push(id);
                        }
                    }
                }
            }
        }
    }
    walk_supertypes_for_member_type(s, scope, name, initial)
}

fn walk_supertypes_for_member_type(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
    initial: Vec<ClassId>,
) -> Result<Option<ClassId>> {
    let mut visited = FxHashSet::default();
    let mut found: Option<ClassId> = None;
    let mut level = initial;
    while !level.is_empty() {
        let mut next = Vec::new();
        for ancestor in level {
            if !visited.insert(ancestor) {
                continue;
            }
            let inner = ancestor.nested(name);
            if s.class_exists(inner)? {
                // An inaccessible member type is not inherited, but it still hides same-named
                // member types of the ancestor's own supertypes (JLS 8.5; e.g. the private
                // `WeakHashMap.Entry` hides `Map.Entry`). Deviation from java-direct, which keeps
                // searching above it.
                if is_inherited_member_type_accessible(s, scope, inner)? {
                    if found.is_some_and(|f| f != inner) {
                        return Ok(None);
                    }
                    found = Some(inner);
                }
            } else {
                // Expand even when a sibling matched, to detect a conflicting deeper match.
                next.extend(s.direct_supertype_ids(ancestor)?.iter().copied());
            }
        }
        level = next;
    }
    Ok(found)
}

fn is_inherited_member_type_accessible(
    s: &JavaModelSession,
    scope: &Scope,
    inner: ClassId,
) -> Result<bool> {
    let Some(shape) = s.class_shape(inner)? else {
        return Ok(true);
    };
    Ok(match shape.visibility {
        JavaVisibility::Private => false,
        JavaVisibility::Package => inner.package() == scope.package(),
        JavaVisibility::ProtectedAndPackage | JavaVisibility::ProtectedStatic => {
            if inner.package() == scope.package() {
                return Ok(true);
            }
            let Some(declaring) = inner.outer() else {
                return Ok(true);
            };
            let mut use_site = scope.containing;
            while let Some(c) = use_site {
                if is_subclass_of(s, c, declaring)? {
                    return Ok(true);
                }
                use_site = c.outer();
            }
            false
        }
        JavaVisibility::Public | JavaVisibility::Local => true,
    })
}

pub(crate) fn is_subclass_of(
    s: &JavaModelSession,
    class: ClassId,
    superclass: ClassId,
) -> Result<bool> {
    if class == superclass {
        return Ok(true);
    }
    let mut visited = FxHashSet::default();
    visited.insert(class);
    let mut level: Vec<ClassId> = s.direct_supertype_ids(class)?.to_vec();
    while !level.is_empty() {
        let mut next = Vec::new();
        for a in level {
            if a == superclass {
                return Ok(true);
            }
            if visited.insert(a) {
                next.extend(s.direct_supertype_ids(a)?.iter().copied());
            }
        }
        level = next;
    }
    Ok(false)
}

// ------------------------------------------------------------------ constants

/// Evaluates a constant expression in `scope` (JLS 15.29), resolving constant names per JLS 6.5.6.
pub(crate) fn evaluate_constant(
    s: &JavaModelSession,
    scope: &Scope,
    expr: &Expr,
) -> Result<Option<JavaConstant>> {
    let text = scope.file.text.clone();
    constant::evaluate(&text, expr, &mut |parts| constant_name(s, scope, parts))
}

fn constant_name(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[Name],
) -> Result<Option<JavaConstant>> {
    let (&field, qualifier) = parts.split_last().expect("names are non-empty");
    if !qualifier.is_empty() {
        let Some(class) = resolve(s, scope, qualifier)? else {
            return Ok(None);
        };
        return field_in_hierarchy(s, class, field);
    }
    // Fields of the enclosing classes (declared or inherited), innermost first.
    let mut current = scope.containing;
    while let Some(c) = current {
        if let Some(owner) = field_owner(s, c, field)? {
            return s.constant_value(owner, field);
        }
        current = c.outer();
    }
    let imports = &scope.file.imports;
    if let Some(fq) = imports.static_single.get(&field) {
        if let Some(class) = fq
            .parent()
            .map(|p| resolve_as_class_id(s, p))
            .transpose()?
            .flatten()
        {
            return field_in_hierarchy(s, class, field);
        }
    }
    for &star in &imports.static_star {
        if let Some(class) = resolve_as_class_id(s, star)? {
            if let Some(owner) = field_owner(s, class, field)? {
                return s.constant_value(owner, field);
            }
        }
    }
    Ok(None)
}

/// The class a static on-demand import brings field `name` from (for enum entries written as
/// bare names).
pub(crate) fn static_star_field_owner(
    s: &JavaModelSession,
    scope: &Scope,
    name: Name,
) -> Result<Option<ClassId>> {
    for &star in &scope.file.imports.static_star {
        if let Some(class) = resolve_as_class_id(s, star)? {
            if field_owner(s, class, name)?.is_some() {
                return Ok(Some(class));
            }
        }
    }
    Ok(None)
}

fn field_in_hierarchy(
    s: &JavaModelSession,
    class: ClassId,
    field: Name,
) -> Result<Option<JavaConstant>> {
    match field_owner(s, class, field)? {
        Some(owner) => s.constant_value(owner, field),
        // Kotlin `const val`s are not seen as declared fields by every provider.
        None => s.constant_value(class, field),
    }
}

/// The class declaring field `name` as a member of `class` (declared or inherited, BFS).
fn field_owner(s: &JavaModelSession, class: ClassId, name: Name) -> Result<Option<ClassId>> {
    let mut visited = FxHashSet::default();
    let mut level = vec![class];
    while !level.is_empty() {
        let mut next = Vec::new();
        for c in level {
            if !visited.insert(c) {
                continue;
            }
            if s.declares_field(c, name)? {
                return Ok(Some(c));
            }
            next.extend(s.direct_supertype_ids(c)?.iter().copied());
        }
        level = next;
    }
    Ok(None)
}
