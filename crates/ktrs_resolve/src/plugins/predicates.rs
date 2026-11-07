//! Declaration predicates and their matching against classes, with the annotation resolution of
//! the COMPILER_REQUIRED_ANNOTATIONS phase they rely on.
//!
//! Port of compiler/fir/tree/src/org/jetbrains/kotlin/fir/extensions/predicate/
//! {AbstractPredicate, DeclarationPredicate}.kt, compiler/fir/semantics.api/src/org/jetbrains/
//! kotlin/fir/extensions/FirPredicateBasedProviderImpl.kt (`matches`,
//! `markedWithMetaAnnotationImpl`) and of the annotation type resolution of compiler/fir/
//! resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/plugin/
//! AbstractFirSpecificAnnotationResolveTransformer.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Upstream resolves (with the file's importing scopes only and without expanding type aliases)
//! the annotations whose short name may denote a plugin annotation, saves those that are plugin
//! annotations or marked with a registered meta-annotation, and indexes them per declaration.
//! Here the annotation types of a source class are resolved on demand and cached in its
//! declaring session; matching keeps the classes that upstream would have saved. Following
//! every resolved annotation in the meta-annotation walk is equivalent to following the saved
//! ones: an unsaved annotation is not marked with a registered meta-annotation.
//!
//! Only class-like declarations are matched (the emulated plugins never ask about callables);
//! local classes are not supported.

use rustc_hash::FxHashSet;

use ktrs_sema::hir::ExprKind;
use ktrs_sema::name::{ClassId, FqName};
use ktrs_sema::symbols::{ClassSymbol, Origin, SessionId};

use crate::member_scopes::concurrent::leak_slice;
use crate::session::Resolver;
use crate::type_resolver::{TypeResolutionConfiguration, TypeResolver};

/// A resolved annotation of a source declaration (`FirAnnotationCall` after
/// COMPILER_REQUIRED_ANNOTATIONS: its class and whether the call has arguments).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompilerRequiredAnnotation {
    pub class_id: ClassId,
    /// `annotationCall.arguments.isNotEmpty()`.
    pub has_arguments: bool,
}

/// `DeclarationPredicate` (the forms the emulated plugins use).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeclarationPredicate {
    /// `annotated(annotations)`.
    AnnotatedWith(Vec<FqName>),
    /// `metaAnnotated(metaAnnotations, includeItself)`.
    MetaAnnotatedWith { meta_annotations: Vec<FqName>, include_itself: bool },
    /// `a or b`.
    Or(Box<DeclarationPredicate>, Box<DeclarationPredicate>),
}

impl DeclarationPredicate {
    pub fn annotated(annotations: &[FqName]) -> DeclarationPredicate {
        DeclarationPredicate::AnnotatedWith(annotations.to_vec())
    }

    pub fn meta_annotated(meta_annotations: &[FqName], include_itself: bool) -> DeclarationPredicate {
        DeclarationPredicate::MetaAnnotatedWith { meta_annotations: meta_annotations.to_vec(), include_itself }
    }

    pub fn or(self, other: DeclarationPredicate) -> DeclarationPredicate {
        DeclarationPredicate::Or(Box::new(self), Box::new(other))
    }

    /// `predicate.annotations` / `predicate.metaAnnotations` (for `FirRegisteredPluginAnnotations`).
    pub fn collect(&self, annotations: &mut Vec<FqName>, meta_annotations: &mut Vec<FqName>) {
        match self {
            DeclarationPredicate::AnnotatedWith(a) => extend_unique(annotations, a),
            DeclarationPredicate::MetaAnnotatedWith { meta_annotations: m, .. } => extend_unique(meta_annotations, m),
            DeclarationPredicate::Or(a, b) => {
                a.collect(annotations, meta_annotations);
                b.collect(annotations, meta_annotations);
            }
        }
    }
}

fn extend_unique(v: &mut Vec<FqName>, items: &[FqName]) {
    for i in items {
        if !v.contains(i) {
            v.push(*i);
        }
    }
}

/// The annotation classes of a source class-like declaration, resolved as at
/// COMPILER_REQUIRED_ANNOTATIONS (importing scopes of the file, type aliases not expanded);
/// unresolved annotations are left out. Empty for non-source classes. Cached in the declaring
/// session.
pub fn resolved_annotations(r: &Resolver, sym: ClassSymbol) -> &'static [CompilerRequiredAnnotation] {
    let Origin::Source { session, .. } = sym.data().origin else { return &[] };
    let plugins = &r.session(session).plugins;
    plugins.annotations.get_or_insert_with(sym, || leak_slice(resolve_annotations(r, sym)))
}

fn resolve_annotations(r: &Resolver, sym: ClassSymbol) -> Vec<CompilerRequiredAnnotation> {
    let Some((s, info)) = r.source_class(sym) else { return Vec::new() };
    let file = s.file(info.file_idx);
    let decl = file.decl(info.decl);
    if decl.annotations.is_empty() {
        return Vec::new();
    }
    let scopes = crate::scopes::file_scopes(r, s.id, info.file_idx).scopes.clone();
    // `classDeclarationsStack` of the transformer: the outer classes and the class itself.
    let mut containing = vec![sym];
    let mut c = sym;
    while let Some(outer) = r.containing_class(s.id, c) {
        containing.push(outer);
        c = outer;
    }
    containing.reverse();
    let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &containing };
    // `expandTypeAliases = false`: COMPILER_REQUIRED_ANNOTATIONS precedes SUPER_TYPES.
    let mut tr = TypeResolver::new(r, s.id, info.file_idx, false);
    let mut result = Vec::new();
    for &a in &decl.annotations {
        // Error type refs are reported by the TYPES phase, which resolves the same refs again.
        let Some(class_id) = tr.resolve_annotation_type(cfg, a) else { continue };
        let has_arguments = match &file.expr(a).kind {
            ExprKind::AnnotationCall { arguments, .. } => !arguments.is_empty(),
            k => panic!("annotation {a:?} of {:?} is {k:?}", sym.class_id()),
        };
        result.push(CompilerRequiredAnnotation { class_id, has_arguments });
    }
    result
}

/// The annotation class ids of any class-like symbol: resolved compiler-required annotations of
/// sources, deserialized annotations of binaries.
fn annotation_class_ids(r: &Resolver, sym: ClassSymbol) -> Vec<ClassId> {
    match sym.data().origin {
        Origin::Source { .. } => resolved_annotations(r, sym).iter().map(|a| a.class_id).collect(),
        _ => sym.data().annotations.get().map(|a| a.iter().map(|x| x.class_id).collect()).unwrap_or_default(),
    }
}

/// `FirPredicateBasedProvider.matches(predicate, declaration)` for a class-like symbol, from the
/// point of view of `session`. Source declarations of a session are matched against the
/// annotations that their own session registered (upstream delegates to the declaring session's
/// provider); binaries are matched against all their annotations; plugin-generated declarations
/// match nothing.
pub fn matches(r: &Resolver, session: SessionId, predicate: &DeclarationPredicate, sym: ClassSymbol) -> bool {
    match predicate {
        DeclarationPredicate::Or(a, b) => matches(r, session, a, sym) || matches(r, session, b, sym),
        DeclarationPredicate::AnnotatedWith(annotations) => match sym.data().origin {
            Origin::Source { session: declaring, .. } => {
                let registered = &r.session(declaring).plugins.registered.annotations;
                resolved_annotations(r, sym).iter().any(|a| {
                    let fq = a.class_id.as_fq_name();
                    annotations.contains(&fq) && registered.contains(&fq)
                })
            }
            Origin::Library { .. } | Origin::Java { .. } | Origin::JavaSource { .. } | Origin::BuiltIns => {
                annotation_class_ids(r, sym).iter().any(|c| annotations.contains(&c.as_fq_name()))
            }
            Origin::Local { .. } | Origin::Synthetic { .. } | Origin::Plugin { .. } => false,
        },
        DeclarationPredicate::MetaAnnotatedWith { meta_annotations, include_itself } => {
            let (lookup_session, meta): (SessionId, Vec<FqName>) = match sym.data().origin {
                Origin::Source { session: declaring, .. } => {
                    let registered = &r.session(declaring).plugins.registered.meta_annotations;
                    (declaring, meta_annotations.iter().copied().filter(|m| registered.contains(m)).collect())
                }
                Origin::Local { .. } | Origin::Synthetic { .. } | Origin::Plugin { .. } => return false,
                _ => (session, meta_annotations.clone()),
            };
            if meta.is_empty() {
                return false;
            }
            annotation_class_ids(r, sym)
                .into_iter()
                .any(|a| marked_with_meta_annotation(r, lookup_session, a, &meta, *include_itself, &mut FxHashSet::default()))
        }
    }
}

/// `ConeKotlinType.markedWithMetaAnnotationImpl` for the annotation class `annotation`.
pub fn marked_with_meta_annotation(
    r: &Resolver,
    session: SessionId,
    annotation: ClassId,
    meta_annotations: &[FqName],
    include_itself: bool,
    visited: &mut FxHashSet<ClassSymbol>,
) -> bool {
    let Some(symbol) = r.class_like(session, annotation) else { return false };
    if !matches!(symbol.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) {
        return false;
    }
    if !visited.insert(symbol) {
        return false;
    }
    if meta_annotations.contains(&symbol.class_id().as_fq_name()) {
        return include_itself;
    }
    annotation_class_ids(r, symbol).into_iter().any(|a| marked_with_meta_annotation(r, session, a, meta_annotations, true, visited))
}

/// `getAnnotationByClassId` over the compiler-required annotations of a source class.
pub fn compiler_required_annotation(r: &Resolver, sym: ClassSymbol, class_id: ClassId) -> Option<CompilerRequiredAnnotation> {
    resolved_annotations(r, sym).iter().copied().find(|a| a.class_id == class_id)
}
