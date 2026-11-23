//! Type resolution of type references.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/providers/impl/
//! {FirTypeResolverImpl, FirTypeCandidateCollector, FirQualifierResolverImpl}.kt and
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirSpecificTypeResolverTransformer.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; resolved type refs are not materialized: [`TypeResolver::resolve_type_ref`] returns
//! the cone type and collects the diagnostics `ErrorNodeDiagnosticCollectorComponent` would
//! report for the error type refs (the ref itself and nested ones), mapped as in
//! `coneDiagnosticToFirDiagnostic.kt`.
//!
//! Not ported: context-sensitive resolution of sealed class inheritors,
//! union (rich error) types, plugin function type kinds, deprecation (`HIDDEN`) of source
//! classifiers (their annotations are resolved later).

use smallvec::SmallVec;

use ktrs_sema::hir::{
    ExprKind, FileId, FunctionTypeParameter, HirFile, QualifierPart, Source, SrcKind, TypeProjectionRef, TypeRefId, TypeRefKind,
};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, SessionId, TypeParamOwner};
use ktrs_sema::types::{attr_flags, Args, Attrs, ErrorKind, Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::TypeContext;

use crate::diagnostics::{Diagnostic, Positioning};
use crate::scopes::{Scope, ScopeClassifier, ScopeSubstitution};
use crate::session::{is_own_type_parameter, Resolver};
use crate::source_provider::{DeclSymbol, FileSymbols};
use crate::visibility;

/// `TypeResolutionConfiguration`.
#[derive(Clone, Copy)]
pub struct TypeResolutionConfiguration<'a> {
    /// Scopes, innermost first.
    pub scopes: &'a [Scope],
    /// `containingClassDeclarations` (outermost first).
    pub containing_classes: &'a [ClassSymbol],
}

/// `ConeDiagnostic`s of type resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConeDiag {
    /// `ConeUnresolvedTypeQualifierError` with the smallest unresolvable prefix.
    UnresolvedTypeQualifier(SmallVec<[(Name, Source); 2]>),
    /// `ConeTypeVisibilityError` (INVISIBLE_REFERENCE on the last part of the prefix).
    TypeVisibility { symbol: ClassSymbol, source: Source },
    /// `ConeVisibilityError` on non-user types.
    Visibility(ClassSymbol),
    /// `ConeWrongNumberOfTypeArgumentsError`.
    WrongNumberOfTypeArguments { desired: usize, symbol: ClassSymbol, source: Source, on_list: bool },
    /// `ConeTypeArgumentsForOuterClassWhenNestedReferencedError`.
    TypeArgumentsForOuterClassWhenNestedReferenced { part_source: Source },
    /// `ConeOuterClassArgumentsRequired`.
    OuterClassArgumentsRequired(ClassSymbol),
    /// `ConeUnexpectedTypeArgumentsError` (type arguments on a type parameter).
    UnexpectedTypeArguments { part_source: Source },
    /// `ConeSimpleDiagnostic(EnumEntryAsType)`.
    EnumEntryAsType,
    /// `ConeSimpleDiagnostic(IsEnumEntry)`: an enum entry named in the type of `is`.
    IsEnumEntry,
    /// `ConeAmbiguityError` with successful candidates.
    Ambiguity(Vec<crate::checkers::context::Sym>),
    /// `ConeSimpleDiagnostic(LoopInSupertype)`.
    LoopInSupertype,
    /// `ConeSimpleDiagnostic(RecursiveTypealiasExpansion)`.
    RecursiveTypealiasExpansion,
    /// `ConeTypeParameterSupertype`.
    TypeParameterSupertype,
    /// `ConeForbiddenIntersection` (reported by `FirDefinitelyNotNullableChecker`).
    ForbiddenIntersection,
    /// `ConeCyclicTypeBound` (reported by `FirCyclicTypeBoundsChecker`).
    CyclicTypeBound,
    /// A diagnostic created by the raw builder (syntax errors etc., reported elsewhere).
    RawBuilder,
    /// Not modeled (union types, ...).
    Unsupported,
}

/// Maps a type-ref diagnostic to the FIR diagnostic (`toFirDiagnostics`) reported on the error
/// type ref with `source`.
pub fn cone_diag_to_diagnostic(r: &Resolver, session: SessionId, file: FileId, source: Source, d: &ConeDiag) -> Option<Diagnostic> {
    use crate::calls::diagnostics::{invisible_reference_args, unresolved_reference_args};
    use crate::checkers::context::Sym;
    let e = |src: Source, pos: Positioning, factory: &'static str, args: Vec<String>| Some(Diagnostic::error(file, src, pos, factory, args));
    match d {
        ConeDiag::UnresolvedTypeQualifier(parts) => {
            let (name, last_source) = *parts.last()?;
            if source.is_real() {
                if name.as_str() == "_" && parts.len() == 1 {
                    return e(last_source, Positioning::Default, "PLACEHOLDER_PROJECTION_IN_TYPEREF", vec![]);
                }
                e(last_source, Positioning::ReferencedNameByQualified, "UNRESOLVED_REFERENCE", unresolved_reference_args(name.as_str(), None, None))
            } else {
                let q = parts.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(".");
                e(source, Positioning::ReferencedNameByQualified, "UNRESOLVED_REFERENCE", unresolved_reference_args(&q, None, None))
            }
        }
        ConeDiag::TypeVisibility { symbol, source: s } => {
            e(*s, Positioning::ReferenceByQualified, "INVISIBLE_REFERENCE", invisible_reference_args(r, session, Sym::Class(*symbol)))
        }
        ConeDiag::Visibility(symbol) => e(source, Positioning::ReferenceByQualified, "INVISIBLE_REFERENCE", invisible_reference_args(r, session, Sym::Class(*symbol))),
        ConeDiag::WrongNumberOfTypeArguments { desired, symbol, source: s, on_list } => e(
            *s,
            if *on_list { Positioning::TypeArgumentListOfQualifierPart } else { Positioning::TypeArgumentListOrSelf },
            "WRONG_NUMBER_OF_TYPE_ARGUMENTS",
            vec![desired.to_string(), crate::checkers::symbol_renderer::class(r, session, *symbol)],
        ),
        ConeDiag::TypeArgumentsForOuterClassWhenNestedReferenced { part_source } => {
            e(*part_source, Positioning::TypeArgumentListOfQualifierPart, "TYPE_ARGUMENTS_FOR_OUTER_CLASS_WHEN_NESTED_REFERENCED", vec![])
        }
        ConeDiag::OuterClassArgumentsRequired(symbol) => {
            e(source, Positioning::Default, "OUTER_CLASS_ARGUMENTS_REQUIRED", vec![outer_class_arguments_required(*symbol)])
        }
        ConeDiag::UnexpectedTypeArguments { part_source } => {
            e(*part_source, Positioning::TypeArgumentListOfQualifierPart, "TYPE_ARGUMENTS_NOT_ALLOWED", vec!["for type parameters".into()])
        }
        ConeDiag::EnumEntryAsType => e(source, Positioning::SelectorByQualified, "ENUM_ENTRY_AS_TYPE", vec![]),
        ConeDiag::IsEnumEntry => e(source, Positioning::Default, "IS_ENUM_ENTRY", vec![]),
        // `SYMBOLS_ON_NEXT_LINES`.
        ConeDiag::Ambiguity(candidates) => {
            let rendered = candidates.iter().map(|s| format!("\n{}", crate::checkers::symbol_renderer::symbol(r, session, *s))).collect();
            e(source, Positioning::ReferenceByQualified, "OVERLOAD_RESOLUTION_AMBIGUITY", vec![rendered])
        }
        ConeDiag::LoopInSupertype => e(source, Positioning::Default, "CYCLIC_INHERITANCE_HIERARCHY", vec![]),
        ConeDiag::RecursiveTypealiasExpansion => e(source, Positioning::Default, "RECURSIVE_TYPEALIAS_EXPANSION", vec![]),
        ConeDiag::TypeParameterSupertype => {
            e(source, Positioning::Default, "SUPERTYPE_NOT_A_CLASS_OR_INTERFACE", vec!["it is a type parameter".into()])
        }
        ConeDiag::ForbiddenIntersection | ConeDiag::CyclicTypeBound | ConeDiag::RawBuilder | ConeDiag::Unsupported => None,
    }
}

/// `RENDER_CLASS_OR_OBJECT_NAME_QUOTED`: `class 'Inner'` (short name).
pub(crate) fn outer_class_arguments_required(c: ktrs_sema::symbols::ClassSymbol) -> String {
    use ktrs_sema::hir::ClassKind;
    let st = c.data().status.get().copied();
    let prefix = match c.data().like {
        ktrs_sema::symbols::ClassLikeKind::TypeAlias => "typealias",
        ktrs_sema::symbols::ClassLikeKind::Class(k) => {
            if st.is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::COMPANION)) {
                "companion object"
            } else if k == ClassKind::Interface {
                "interface"
            } else if k == ClassKind::EnumClass {
                "enum class"
            } else if k == ClassKind::EnumEntry {
                "enum entry"
            } else if c.class_id().is_local() {
                "object"
            } else {
                "class"
            }
        }
        ktrs_sema::symbols::ClassLikeKind::AnonymousObject => "object",
    };
    format!("{prefix} '{}'", c.class_id().short_name().as_str())
}

/// A resolved type reference: the cone type and the diagnostic of the error type ref (if any).
#[derive(Clone, Debug)]
pub struct ResolvedTypeRef {
    pub ty: TypeId,
    pub diagnostic: Option<ConeDiag>,
}

impl ResolvedTypeRef {
    pub fn is_error(&self) -> bool {
        self.diagnostic.is_some() || self.ty.is_error()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Applicability {
    Hidden,
    VisibilityError,
    Resolved,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CandidateSymbol {
    Classifier(ScopeClassifier),
    EnumEntry(CallableSymbol),
}

#[derive(Clone, Debug)]
struct TypeCandidate {
    symbol: CandidateSymbol,
    substitution: Option<ScopeSubstitution>,
    visibility_error: bool,
}

enum TypeResolutionResult {
    Resolved(TypeCandidate),
    Ambiguity(Vec<CandidateSymbol>),
    Unresolved,
}

/// `FirTypeCandidateCollector`.
struct Collector {
    candidates: Vec<TypeCandidate>,
    applicability: Option<Applicability>,
}

/// Resolves type refs of one file's arena (`FirSpecificTypeResolverTransformer` +
/// `FirTypeResolverImpl`).
pub struct TypeResolver<'a> {
    pub r: &'a Resolver,
    pub session: SessionId,
    pub file: &'a HirFile,
    pub file_symbols: &'a FileSymbols,
    /// The body arena whose type refs are resolved (`None`: the file arena), with the symbols of
    /// its local declarations (local type parameters).
    pub body: Option<(&'a ktrs_sema::hir::Body, &'a [Option<crate::body::LocalSymbol>])>,
    /// `expandTypeAliases` of the transformer (false while resolving supertypes).
    pub expand_type_aliases: bool,
    /// `withBareTypes`: the next user type may omit its type arguments (`x is List`).
    pub bare_types_allowed: bool,
    /// `withIsOperandOfIsOperator`: the type ref is the right-hand side of `is`/`!is` (not reset
    /// for its type arguments, as in `FirSpecificTypeResolverTransformer`).
    pub is_operand_of_is_operator: bool,
    /// Diagnostics of error type refs met so far.
    pub diagnostics: Vec<Diagnostic>,
    /// Resolved classes of the type annotations met so far (`annotationTypeRef` of the
    /// annotations of a type ref, read by the type annotation checker).
    pub type_annotation_classes: Vec<(ktrs_sema::hir::ExprId, ClassId)>,
    /// Resolved types of the annotations met so far whose type ref names a type alias (the
    /// expanded type with its abbreviation; read by the semantic model only).
    pub aliased_annotation_types: Vec<(ktrs_sema::hir::ExprId, TypeId)>,
}

fn part_args(p: &QualifierPart) -> &[TypeProjectionRef] {
    &p.type_arguments
}

impl<'a> TypeResolver<'a> {
    pub fn new(r: &'a Resolver, session: SessionId, file_idx: u32, expand_type_aliases: bool) -> TypeResolver<'a> {
        let s = r.session(session);
        TypeResolver {
            r,
            session,
            file: s.file(file_idx),
            file_symbols: &s.sources.file_symbols[file_idx as usize],
            body: None,
            expand_type_aliases,
            bare_types_allowed: false,
            is_operand_of_is_operator: false,
            diagnostics: Vec::new(),
            type_annotation_classes: Vec::new(),
            aliased_annotation_types: Vec::new(),
        }
    }

    /// A resolver for the type refs of a body arena.
    pub fn for_body(
        r: &'a Resolver,
        session: SessionId,
        file_idx: u32,
        body: &'a ktrs_sema::hir::Body,
        local_symbols: &'a [Option<crate::body::LocalSymbol>],
    ) -> TypeResolver<'a> {
        let mut t = TypeResolver::new(r, session, file_idx, true);
        t.body = Some((body, local_symbols));
        t
    }

    fn arena_type_ref(&self, id: TypeRefId) -> &'a ktrs_sema::hir::TypeRef {
        match self.body {
            Some((b, _)) => b.type_ref(id),
            None => self.file.type_ref(id),
        }
    }

    fn arena_expr(&self, id: ktrs_sema::hir::ExprId) -> &'a ktrs_sema::hir::Expr {
        match self.body {
            Some((b, _)) => b.expr(id),
            None => self.file.expr(id),
        }
    }

    fn ctx_env(&self) -> crate::session::SessionEnv<'a> {
        self.r.env(self.session)
    }

    fn report(&mut self, source: Source, d: &ConeDiag) {
        if let Some(diag) = cone_diag_to_diagnostic(self.r, self.session, self.file.id, source, d) {
            self.diagnostics.push(diag);
        }
    }

    /// `transformTypeRef`: resolves `id` and reports its error (and the errors of nested type
    /// refs). `None` for implicit type refs (resolved later).
    pub fn resolve_type_ref(&mut self, cfg: TypeResolutionConfiguration<'_>, id: TypeRefId) -> Option<ResolvedTypeRef> {
        let tr = self.arena_type_ref(id);
        let source = tr.source;
        let resolved = match &tr.kind {
            TypeRefKind::Implicit => return None,
            _ => self.resolve_type(cfg, id),
        };
        if let Some(d) = &resolved.diagnostic {
            let report_source = match d {
                ConeDiag::UnexpectedTypeArguments { .. } => source,
                _ => source,
            };
            let d = d.clone();
            self.report(report_source, &d);
        }
        Some(resolved)
    }

    /// Resolved type of a type ref (implicit refs must not reach here).
    fn resolve_type(&mut self, cfg: TypeResolutionConfiguration<'_>, id: TypeRefId) -> ResolvedTypeRef {
        let tr = self.arena_type_ref(id);
        let annotations = tr.annotations.clone();
        let ok = |ty| ResolvedTypeRef { ty, diagnostic: None };
        match &tr.kind {
            TypeRefKind::Implicit => panic!("implicit type ref {id:?} reached type resolution"),
            TypeRefKind::ImplicitBuiltin(c) => ok(TypeId::class(*c, Args::new(), false)),
            TypeRefKind::ImplicitNullableAny => ok(standard_types().nullable_any),
            TypeRefKind::Resolved(t) => ok(*t),
            TypeRefKind::TypeParameter(r) => {
                // In the file arena, `Local` and `File` both denote file declarations.
                match (*r, self.body) {
                    (ktrs_sema::hir::DeclRef::Local(decl), Some((_, locals))) => match locals.get(decl.idx()).copied().flatten() {
                        Some(crate::body::LocalSymbol::TypeParameter(p)) => ok(TypeId::type_parameter(p, false)),
                        other => panic!("local type parameter ref {decl:?} maps to {other:?}"),
                    },
                    (ktrs_sema::hir::DeclRef::File(decl) | ktrs_sema::hir::DeclRef::Local(decl), _) => match self.file_symbols.get(decl) {
                        Some(DeclSymbol::TypeParameter(p)) => ok(TypeId::type_parameter(p, false)),
                        other => panic!("type parameter ref {decl:?} maps to {other:?}"),
                    },
                }
            }
            TypeRefKind::Generated { class, args } => {
                let args: Args = args
                    .clone()
                    .into_iter()
                    .map(|a| match self.resolve_type_ref(cfg, a) {
                        Some(t) => Projection::Invariant(t.ty),
                        None => panic!("implicit type argument in generated type ref"),
                    })
                    .collect();
                ok(TypeId::class(*class, args, false))
            }
            TypeRefKind::Error { partially_resolved, .. } => {
                if let Some(p) = partially_resolved {
                    let _ = self.resolve_type_ref(cfg, *p);
                }
                ResolvedTypeRef { ty: TypeId::error(ErrorKind::Other("raw builder error".into())), diagnostic: Some(ConeDiag::RawBuilder) }
            }
            TypeRefKind::Dynamic { nullable } => {
                // `ConeDynamicType.create`; reported by `FirDynamicUnsupportedChecker` on the JVM.
                let attrs = self.compute_type_attributes(cfg, &annotations, false);
                let lower = TypeId::class(standard_class_ids().nothing, Args::new(), false);
                let upper = standard_types().nullable_any;
                let _ = nullable;
                let ty = TypeId::intern(ktrs_sema::types::TypeData { kind: TypeKind::Dynamic { lower, upper }, attrs });
                if tr.source.is_real() {
                    self.diagnostics.push(Diagnostic::error(
                        self.file.id,
                        tr.source,
                        Positioning::Default,
                        "UNSUPPORTED",
                        vec!["Dynamic type is only supported in Kotlin JS.".into()],
                    ));
                }
                ok(ty)
            }
            TypeRefKind::Intersection { left, right, .. } => {
                let l = self.resolve_type_ref(cfg, *left);
                let _ = self.resolve_type_ref(cfg, *right);
                match l {
                    Some(l) if matches!(l.ty.kind(), TypeKind::TypeParameter { .. }) => ok(TypeId::definitely_not_null(l.ty)),
                    _ => ResolvedTypeRef { ty: TypeId::error(ErrorKind::Other("forbidden intersection".into())), diagnostic: Some(ConeDiag::ForbiddenIntersection) },
                }
            }
            TypeRefKind::Union { types, .. } => {
                for t in types.clone() {
                    let _ = self.resolve_type_ref(cfg, t);
                }
                ResolvedTypeRef { ty: TypeId::error(ErrorKind::Other("union types".into())), diagnostic: Some(ConeDiag::Unsupported) }
            }
            TypeRefKind::Function { receiver, context_parameters, parameters, return_type, is_suspend, nullable } => {
                let (receiver, context_parameters, parameters, return_type, is_suspend, nullable) =
                    (*receiver, context_parameters.clone(), parameters.clone(), *return_type, *is_suspend, *nullable);
                self.create_function_type(cfg, receiver, &context_parameters, &parameters, return_type, is_suspend, nullable, &annotations)
            }
            TypeRefKind::User { qualifier, nullable } => {
                let (qualifier, nullable) = (qualifier.clone(), *nullable);
                let bare = std::mem::replace(&mut self.bare_types_allowed, false);
                self.resolve_user_type_ref(cfg, id, &qualifier, nullable, &annotations, bare)
            }
        }
    }

    fn resolved_or_error(&mut self, cfg: TypeResolutionConfiguration<'_>, id: TypeRefId) -> TypeId {
        match self.resolve_type_ref(cfg, id) {
            Some(t) => t.ty,
            None => TypeId::error(ErrorKind::Other("implicit type in type position".into())),
        }
    }

    /// `createFunctionType`.
    #[allow(clippy::too_many_arguments)]
    fn create_function_type(
        &mut self,
        cfg: TypeResolutionConfiguration<'_>,
        receiver: Option<TypeRefId>,
        context_parameters: &[TypeRefId],
        parameters: &[FunctionTypeParameter],
        return_type: TypeRefId,
        is_suspend: bool,
        nullable: bool,
        annotations: &[ktrs_sema::hir::ExprId],
    ) -> ResolvedTypeRef {
        // Children first (`functionTypeRef.transformChildren`).
        let mut params: Args = Args::new();
        for c in context_parameters {
            params.push(Projection::Invariant(self.resolved_or_error(cfg, *c)));
        }
        if let Some(r) = receiver {
            params.push(Projection::Invariant(self.resolved_or_error(cfg, r)));
        }
        for p in parameters {
            let t = self.resolved_or_error(cfg, p.type_ref);
            let t = match p.name {
                Some(name) => with_parameter_name_attribute(t, name),
                None => t,
            };
            params.push(Projection::Invariant(t));
        }
        params.push(Projection::Invariant(self.resolved_or_error(cfg, return_type)));
        let kind = if is_suspend { FunctionTypeKind::SuspendFunction } else { FunctionTypeKind::Function };
        let arity = context_parameters.len() + usize::from(receiver.is_some()) + parameters.len();
        let class_id = kind.numbered_class_id(arity);
        let mut attrs = self.compute_type_attributes(cfg, annotations, true);
        if receiver.is_some() {
            attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
        }
        if !context_parameters.is_empty() {
            attrs.context_function_type_params = context_parameters.len() as u8;
        }
        ResolvedTypeRef { ty: TypeId::class_with_attrs(class_id, params, nullable, attrs), diagnostic: None }
    }

    /// `computeTypeAttributes`: resolves the annotation types of a type ref and maps the
    /// compiler attributes; other annotations are kept as custom attributes.
    fn compute_type_attributes(&mut self, cfg: TypeResolutionConfiguration<'_>, annotations: &[ktrs_sema::hir::ExprId], allow_extension_function_type: bool) -> Attrs {
        let mut attrs = Attrs::default();
        let ids = standard_class_ids();
        for &a in annotations {
            let Some(class_id) = self.resolve_annotation_type(cfg, a) else { continue };
            self.type_annotation_classes.push((a, class_id));
            if class_id == ids.annotations.extension_function_type {
                if allow_extension_function_type {
                    attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
                }
            } else if class_id == ids.annotations.unsafe_variance {
                attrs.flags |= attr_flags::UNSAFE_VARIANCE;
            } else if class_id == ids.annotations.exact {
                attrs.flags |= attr_flags::EXACT;
            } else if class_id == ids.annotations.no_infer {
                attrs.flags |= attr_flags::NO_INFER;
            } else if class_id == ids.annotations.parameter_name {
                // `ParameterNameTypeAttribute`: the first annotation wins; its name is read by
                // `valueParameterName` (`getStringArgument(NAME)`). Only a string literal is read
                // here: an argument naming a constant has no name until it is evaluated.
                if attrs.flags & attr_flags::PARAMETER_NAME == 0 {
                    attrs.flags |= attr_flags::PARAMETER_NAME;
                    attrs.parameter_name = self.parameter_name_argument(a);
                }
                // `ParameterNameTypeAttribute.annotations` keeps every annotation for the
                // REPEATED_ANNOTATION check, which reads this list.
                attrs.annotations.push(class_id);
            } else {
                attrs.annotations.push(class_id);
            }
        }
        attrs
    }

    /// The string literal passed as `name` to a `@ParameterName` annotation of a type ref.
    fn parameter_name_argument(&self, annotation: ktrs_sema::hir::ExprId) -> Option<Name> {
        use ktrs_sema::hir::{ArgumentKind, LiteralValue};
        let ExprKind::AnnotationCall { arguments, arguments_body, .. } = &self.arena_expr(annotation).kind else { return None };
        let argument = match arguments.as_slice() {
            [a] if matches!(a.kind, ArgumentKind::Positional) => a,
            [a] if matches!(&a.kind, ArgumentKind::Named(n) if n.as_str() == "name") => a,
            _ => return None,
        };
        let expr = match self.body {
            Some((b, _)) => b.expr(argument.expr),
            None => self.file.body(*arguments_body).expr(argument.expr),
        };
        match &expr.kind {
            ExprKind::Literal { value: LiteralValue::String(s), .. } => Some(Name::new(s)),
            _ => None,
        }
    }

    /// Resolves the type of an annotation call (`transformAnnotationCall` of the TYPES phase);
    /// the expanded class id of the annotation, if resolved.
    pub fn resolve_annotation_type(&mut self, cfg: TypeResolutionConfiguration<'_>, annotation: ktrs_sema::hir::ExprId) -> Option<ClassId> {
        let ExprKind::AnnotationCall { type_ref, .. } = &self.arena_expr(annotation).kind else {
            panic!("annotation {annotation:?} is not an annotation call")
        };
        let t = self.resolve_type_ref(cfg, *type_ref)?;
        if t.ty.is_error() {
            return None;
        }
        // Also an annotation type that is not a class (a type parameter), for NOT_A_CLASS.
        if t.ty.attrs().abbreviation.is_some() || t.ty.class_id().is_none() {
            self.aliased_annotation_types.push((annotation, t.ty));
        }
        t.ty.class_id()
    }

    // ---------------------------------------------------------------- user types

    fn resolve_type_projection(&mut self, cfg: TypeResolutionConfiguration<'_>, p: &TypeProjectionRef) -> Projection {
        match p {
            TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => Projection::Star,
            TypeProjectionRef::Invariant(t, _) => Projection::Invariant(self.resolved_or_error(cfg, *t)),
            TypeProjectionRef::In(t, _) => Projection::In(self.resolved_or_error(cfg, *t)),
            TypeProjectionRef::Out(t, _) => Projection::Out(self.resolved_or_error(cfg, *t)),
        }
    }

    /// `transformTypeRef` + `resolveType` for a `FirUserTypeRef`, then `transformType` /
    /// `buildErrorType`.
    fn resolve_user_type_ref(
        &mut self,
        cfg: TypeResolutionConfiguration<'_>,
        id: TypeRefId,
        qualifier: &[QualifierPart],
        nullable: bool,
        annotations: &[ktrs_sema::hir::ExprId],
        bare_types_allowed: bool,
    ) -> ResolvedTypeRef {
        let _ = id;
        // `typeRef.transformChildren(this)` with bare types disallowed: type arguments first.
        let part_projections: Vec<SmallVec<[Projection; 2]>> =
            qualifier.iter().map(|p| part_args(p).iter().map(|a| self.resolve_type_projection(cfg, a)).collect()).collect();
        let result = self.resolve_user_type_to_symbol(cfg, qualifier);
        let resolved = self.resolve_user_type(cfg, qualifier, &part_projections, &result, nullable, annotations, bare_types_allowed);
        let candidate = match &result {
            TypeResolutionResult::Resolved(c) => Some(c),
            _ => None,
        };
        let mut ty = resolved.ty;
        let mut diagnostic = resolved.diagnostic;
        if let (Some(c), false) = (candidate, ty.is_error()) {
            if let CandidateSymbol::Classifier(ScopeClassifier::Class(sym)) = c.symbol {
                if sym.data().like == ClassLikeKind::TypeAlias {
                    ty = self.expand_if_type_alias(sym, ty);
                }
            }
        }
        if diagnostic.is_none() {
            if let Some(c) = candidate {
                if c.visibility_error {
                    if let CandidateSymbol::Classifier(ScopeClassifier::Class(sym)) = c.symbol {
                        diagnostic = Some(ConeDiag::Visibility(sym));
                    }
                }
            }
        }
        // `buildErrorType`: smallest unresolvable prefix for unresolved / invisible user types.
        diagnostic = match diagnostic {
            Some(ConeDiag::UnresolvedTypeQualifier(parts)) => {
                let resolved_count = self.partially_resolved_qualifier_count(cfg, qualifier);
                Some(ConeDiag::UnresolvedTypeQualifier(smallest_unresolvable_prefix(&parts, resolved_count)))
            }
            Some(ConeDiag::Visibility(symbol)) => {
                let resolved_count = self.partially_resolved_qualifier_count(cfg, qualifier);
                let parts: SmallVec<[(Name, Source); 2]> = qualifier.iter().map(|p| (p.name, p.source)).collect();
                let prefix = smallest_unresolvable_prefix(&parts, resolved_count);
                Some(ConeDiag::TypeVisibility { symbol, source: prefix.last().expect("non-empty qualifier").1 })
            }
            d => d,
        };
        ResolvedTypeRef { ty, diagnostic }
    }

    /// `expandIfTypeAlias`.
    fn expand_if_type_alias(&self, alias: ClassSymbol, ty: TypeId) -> TypeId {
        let from_library = !alias.data().origin.is_source();
        if !from_library && !self.expand_type_aliases {
            return ty;
        }
        let r = self.r;
        r.fully_expanded_type(self.session, ty, &|a| r.alias_expansion(a))
    }

    /// Number of leading qualifier parts that resolve (`tryCalculatingPartiallyResolvedTypeRef`,
    /// else `calculatePartiallyResolvablePackageSegments`).
    fn partially_resolved_qualifier_count(&mut self, cfg: TypeResolutionConfiguration<'_>, qualifier: &[QualifierPart]) -> usize {
        if qualifier.len() > 1 {
            let mut n = qualifier.len();
            while n > 1 {
                n -= 1;
                let prefix = &qualifier[..n];
                let result = self.resolve_user_type_to_symbol(cfg, prefix);
                // Bare types are allowed: no type argument checks; any diagnostic fails.
                if let TypeResolutionResult::Resolved(c) = &result {
                    if !c.visibility_error {
                        if let CandidateSymbol::Classifier(cl) = c.symbol {
                            let has_unexpected_args =
                                matches!(cl, ScopeClassifier::TypeParameter(_)) && prefix.iter().any(|p| !p.type_arguments.is_empty());
                            if !has_unexpected_args {
                                return n;
                            }
                        }
                    }
                }
            }
        }
        if qualifier.len() <= 1 {
            return 0;
        }
        let mut segments: Vec<Name> = qualifier.iter().map(|p| p.name).collect();
        while segments.len() > 1 {
            segments.pop();
            if self.r.has_package(self.session, FqName::from_segments(segments.iter().copied())) {
                return segments.len();
            }
        }
        0
    }

    /// `resolveUserTypeToSymbol`.
    fn resolve_user_type_to_symbol(&self, cfg: TypeResolutionConfiguration<'_>, qualifier: &[QualifierPart]) -> TypeResolutionResult {
        let mut collector = Collector { candidates: Vec::new(), applicability: None };
        let name = qualifier[0].name;
        let rest = &qualifier[1..];
        for scope in cfg.scopes {
            if collector.applicability == Some(Applicability::Resolved) {
                break;
            }
            let process = |collector: &mut Collector, c: ScopeClassifier, sub: &ScopeSubstitution| {
                if let Some(resolved) = self.resolve_symbol(c, rest) {
                    self.process_candidate(cfg, collector, resolved, Some(sub.clone()));
                }
            };
            match scope {
                Scope::DefaultStarImporting(high, low) => {
                    let mut found = false;
                    high.process_classifiers_by_name(self.r, self.session, name, &mut |c| {
                        process(&mut collector, ScopeClassifier::Class(c), &ScopeSubstitution::default());
                        found = collector.applicability == Some(Applicability::Resolved);
                    });
                    if !found {
                        low.process_classifiers_by_name(self.r, self.session, name, &mut |c| {
                            process(&mut collector, ScopeClassifier::Class(c), &ScopeSubstitution::default());
                        });
                    }
                }
                _ => scope.process_classifiers_by_name_with_substitution(self.r, self.session, name, &mut |c, sub| process(&mut collector, c, sub)),
            }
        }
        if collector.applicability != Some(Applicability::Resolved) {
            if let Some(sym) = self.resolve_fully_qualified_symbol(qualifier) {
                self.process_candidate(cfg, &mut collector, CandidateSymbol::Classifier(ScopeClassifier::Class(sym)), None);
            }
        }
        filter_out_ambiguous_typealiases(&mut collector.candidates, |c| match c.symbol {
            CandidateSymbol::Classifier(ScopeClassifier::Class(k)) => Some(k.class_id()),
            _ => None,
        });
        match collector.candidates.len() {
            0 => TypeResolutionResult::Unresolved,
            1 => TypeResolutionResult::Resolved(collector.candidates.pop().expect("one")),
            _ => TypeResolutionResult::Ambiguity(collector.candidates.iter().map(|c| c.symbol).collect()),
    }
    }

    /// `FirTypeCandidateCollector.processCandidate`.
    fn process_candidate(&self, cfg: TypeResolutionConfiguration<'_>, collector: &mut Collector, symbol: CandidateSymbol, substitution: Option<ScopeSubstitution>) {
        let applicability = match symbol {
            CandidateSymbol::Classifier(ScopeClassifier::Class(c)) => class_applicability(self.r, self.session, self.file.id, cfg.containing_classes, c),
            _ => Applicability::Resolved,
        };
        let visibility_error = applicability == Applicability::VisibilityError;
        if collector.applicability.is_none_or(|a| applicability > a) {
            collector.applicability = Some(applicability);
            collector.candidates.clear();
        }
        if Some(applicability) == collector.applicability && !collector.candidates.iter().any(|c| c.symbol == symbol) {
            collector.candidates.push(TypeCandidate { symbol, substitution, visibility_error });
        }
    }

    /// `resolveSymbol(symbol, remainingQualifier)`.
    fn resolve_symbol(&self, c: ScopeClassifier, rest: &[QualifierPart]) -> Option<CandidateSymbol> {
        match c {
            ScopeClassifier::Class(sym) => {
                if rest.is_empty() {
                    return Some(CandidateSymbol::Classifier(c));
                }
                if let Some(s) = self.resolve_local_class_chain(sym, rest) {
                    return Some(CandidateSymbol::Classifier(ScopeClassifier::Class(s)));
                }
                if let Some(s) = self.resolve_symbol_with_prefix(sym.class_id(), rest) {
                    return Some(CandidateSymbol::Classifier(ScopeClassifier::Class(s)));
                }
                self.resolve_enum_entry_symbol(sym.class_id(), rest).map(CandidateSymbol::EnumEntry)
            }
            ScopeClassifier::TypeParameter(_) => rest.is_empty().then_some(CandidateSymbol::Classifier(c)),
        }
    }

    /// `resolveLocalClassChain`: the nested classifiers of a local class (`A.B` with a local
    /// `A`), which are not in the symbol provider, through their declared member scopes.
    fn resolve_local_class_chain(&self, outermost: ClassSymbol, rest: &[QualifierPart]) -> Option<ClassSymbol> {
        if !outermost.class_id().is_local() || !matches!(outermost.data().like, ClassLikeKind::Class(_)) {
            return None;
        }
        let mut current = outermost;
        for part in rest {
            if !matches!(current.data().like, ClassLikeKind::Class(_)) {
                return None;
            }
            let mut matching = None;
            crate::scopes::nested_classifier_scope(current)?.process_classifiers_by_name_with_substitution(self.r, self.session, part.name, &mut |c, _| {
                if let ScopeClassifier::Class(k) = c {
                    matching = Some(k);
                }
            });
            current = matching?;
        }
        Some(current)
    }

    /// `FirQualifierResolverImpl.resolveSymbolWithPrefix`.
    fn resolve_symbol_with_prefix(&self, prefix: ClassId, rest: &[QualifierPart]) -> Option<ClassSymbol> {
        let relative = rest.iter().fold(prefix.relative(), |acc, p| acc.child(p.name));
        self.r.class_like(self.session, ClassId::new(prefix.package(), relative, false))
    }

    /// `resolveEnumEntrySymbol`.
    fn resolve_enum_entry_symbol(&self, class_id: ClassId, rest: &[QualifierPart]) -> Option<CallableSymbol> {
        let (last, init) = rest.split_last()?;
        let enum_class = if init.is_empty() { self.r.class_like(self.session, class_id)? } else { self.resolve_symbol_with_prefix(class_id, init)? };
        if self.r.class_kind(enum_class) != Some(ktrs_sema::hir::ClassKind::EnumClass) {
            return None;
        }
        crate::java::facade::class_members(enum_class)?.enum_entries.iter().copied().find(|e| e.name() == last.name && e.kind() == CallableKind::EnumEntry)
    }

    /// `FirQualifierResolverImpl.resolveFullyQualifiedSymbol`.
    fn resolve_fully_qualified_symbol(&self, parts: &[QualifierPart]) -> Option<ClassSymbol> {
        if parts.len() <= 1 {
            return None;
        }
        for split in (0..parts.len()).rev() {
            let package = FqName::from_segments(parts[..split].iter().map(|p| p.name));
            let relative = FqName::from_segments(parts[split..].iter().map(|p| p.name));
            if let Some(s) = self.r.class_like(self.session, ClassId::new(package, relative, false)) {
                return Some(s);
            }
        }
        None
    }

    /// `resolveUserType`.
    #[allow(clippy::too_many_arguments)]
    fn resolve_user_type(
        &mut self,
        cfg: TypeResolutionConfiguration<'_>,
        qualifier: &[QualifierPart],
        part_projections: &[SmallVec<[Projection; 2]>],
        result: &TypeResolutionResult,
        nullable: bool,
        annotations: &[ktrs_sema::hir::ExprId],
        bare_types_allowed: bool,
    ) -> ResolvedTypeRef {
        let (symbol, substitution) = match result {
            TypeResolutionResult::Resolved(c) => (Some(c.symbol), c.substitution.clone()),
            _ => (None, None),
        };
        let error = |d: ConeDiag| ResolvedTypeRef { ty: TypeId::error_with(error_kind(&d, qualifier), None, Some(nullable)), diagnostic: Some(d) };
        let mut args: Args = Args::new();
        let is_possible_bare_type = bare_types_allowed && qualifier.iter().all(|p| p.type_arguments.is_empty());
        if let (Some(CandidateSymbol::Classifier(ScopeClassifier::Class(sym))), false) = (symbol, is_possible_bare_type) {
            if let Some(d) = self.init_explicit_type_arguments(sym, qualifier, part_projections, &mut args) {
                return error(d);
            }
            if let Some(d) = self.add_implicit_type_arguments(cfg, sym, substitution.as_ref(), &mut args) {
                return error(d);
            }
        }
        // `mapResultToDiagnosticOrNull`.
        let classifier = match symbol {
            Some(CandidateSymbol::Classifier(c)) => c,
            Some(CandidateSymbol::EnumEntry(_)) => {
                return error(if self.is_operand_of_is_operator { ConeDiag::IsEnumEntry } else { ConeDiag::EnumEntryAsType });
            }
            None => {
                return match result {
                    TypeResolutionResult::Ambiguity(candidates) => error(ConeDiag::Ambiguity(
                        candidates
                            .iter()
                            .map(|&c| match c {
                                CandidateSymbol::Classifier(ScopeClassifier::Class(c)) => crate::checkers::context::Sym::Class(c),
                                CandidateSymbol::Classifier(ScopeClassifier::TypeParameter(p)) => crate::checkers::context::Sym::TypeParameter(p),
                                CandidateSymbol::EnumEntry(e) => crate::checkers::context::Sym::Callable(e),
                            })
                            .collect(),
                    )),
                    _ => error(ConeDiag::UnresolvedTypeQualifier(qualifier.iter().map(|p| (p.name, p.source)).collect())),
                };
            }
        };
        if let ScopeClassifier::TypeParameter(_) = classifier {
            for part in qualifier {
                if !part.type_arguments.is_empty() {
                    return error(ConeDiag::UnexpectedTypeArguments { part_source: part.source });
                }
            }
        }
        let is_function_type = match classifier {
            ScopeClassifier::Class(s) => FunctionTypeKind::of_class_id(s.class_id()).is_some() || is_some_function_class(s.class_id()),
            ScopeClassifier::TypeParameter(_) => false,
        };
        let attrs = self.compute_type_attributes(cfg, annotations, is_function_type);
        let ty = match classifier {
            ScopeClassifier::Class(s) => TypeId::class_with_attrs(s.class_id(), args, nullable, attrs),
            ScopeClassifier::TypeParameter(p) => {
                let t = TypeId::type_parameter(p, nullable);
                if attrs.is_empty() { t } else { t.with_attrs(attrs) }
            }
        };
        ResolvedTypeRef { ty, diagnostic: None }
    }

    /// `initExplicitTypeArguments`.
    fn init_explicit_type_arguments(
        &self,
        symbol: ClassSymbol,
        qualifier: &[QualifierPart],
        part_projections: &[SmallVec<[Projection; 2]>],
        out: &mut Args,
    ) -> Option<ConeDiag> {
        let mut current = Some(symbol);
        let mut allowed = true;
        for (i, part) in qualifier.iter().enumerate().rev() {
            let Some(decl) = current else { break };
            let count = part.type_arguments.len();
            let desired = self.r.own_type_parameter_count(decl);
            if allowed {
                if desired != count {
                    return Some(ConeDiag::WrongNumberOfTypeArguments { desired, symbol: decl, source: part.source, on_list: count != 0 });
                }
            } else if count > 0 {
                return Some(ConeDiag::TypeArgumentsForOuterClassWhenNestedReferenced { part_source: part.source });
            }
            out.extend(part_projections[i].iter().copied());
            allowed = self.r.is_inner(decl);
            current = self.r.containing_class(self.session, decl);
        }
        None
    }

    /// `addImplicitTypeArguments`.
    fn add_implicit_type_arguments(
        &self,
        cfg: TypeResolutionConfiguration<'_>,
        symbol: ClassSymbol,
        substitution: Option<&ScopeSubstitution>,
        out: &mut Args,
    ) -> Option<ConeDiag> {
        let explicit = out.len();
        let mut diagnostic = None;
        let env = self.ctx_env();
        let ctx = TypeContext::new(&env);
        for (i, p) in symbol.data().type_parameters.iter().enumerate() {
            if i < explicit {
                continue;
            }
            let is_outer = !is_own_type_parameter(*p, symbol);
            if !is_outer || self.is_valid_type_parameter_from_outer_declaration(*p, cfg.containing_classes.last().copied()) {
                if let Some(sub) = substitution {
                    if let Some(t) = sub.substitute_or_null(ctx, TypeId::type_parameter(*p, false)) {
                        out.push(Projection::Invariant(t));
                        continue;
                    }
                }
            }
            out.push(Projection::Star);
            if diagnostic.is_none() {
                let owner = match p.data().owner.get() {
                    Some(TypeParamOwner::Class(c)) | Some(TypeParamOwner::TypeAlias(c)) => *c,
                    other => panic!("outer type parameter owned by {other:?}"),
                };
                diagnostic = Some(ConeDiag::OuterClassArgumentsRequired(owner));
            }
        }
        diagnostic
    }

    /// `isValidTypeParameterFromOuterDeclaration`.
    fn is_valid_type_parameter_from_outer_declaration(&self, p: TypeParamId, declaration: Option<ClassSymbol>) -> bool {
        let Some(declaration) = declaration else { return true };
        // A type parameter of an enclosing function or local class (outer parameter of a local
        // class): upstream's `topContainer` is then that function or a local class inside it, which
        // list it. `containing_classes` holds the non-local containers only.
        match p.data().owner.get() {
            Some(TypeParamOwner::Callable(_)) => return true,
            Some(TypeParamOwner::Class(c)) if c.class_id().is_local() => return true,
            _ => {}
        }
        let mut visited: Vec<ClassSymbol> = Vec::new();
        self.contains_type_parameter(p, declaration, &mut visited)
    }

    fn contains_type_parameter(&self, p: TypeParamId, c: ClassSymbol, visited: &mut Vec<ClassSymbol>) -> bool {
        if visited.contains(&c) {
            return false;
        }
        visited.push(c);
        if c.data().type_parameters.contains(&p) {
            return true;
        }
        // Supertypes not resolved yet: `firClassLike` is null for unresolved refs.
        let Some(supertypes) = self.r.published_supertypes(c) else { return true };
        for st in supertypes {
            let Some(sym) = st.class_id().and_then(|id| self.r.class_like(self.session, id)) else { return true };
            let sym = if sym.data().like == ClassLikeKind::TypeAlias {
                let Some(e) = self.r.alias_expansion(sym) else { continue };
                let e = self.r.fully_expanded_type(self.session, e, &|a| self.r.alias_expansion(a));
                match e.class_id().and_then(|id| self.r.class_like(self.session, id)) {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                sym
            };
            if matches!(sym.data().like, ClassLikeKind::Class(_)) && self.contains_type_parameter(p, sym, visited) {
                return true;
            }
        }
        false
    }
}

/// `isSomeFunctionType` for `kotlin.Function` & co. (the attribute is allowed on them).
fn is_some_function_class(id: ClassId) -> bool {
    let ids = standard_class_ids();
    id == ids.function || id == ids.suspend_function || id == ids.kfunction
}

/// `withParameterNameAnnotation`: `@ParameterName(name)` on the type of a named function type
/// parameter (`(s: String) -> Unit`), read by `invoke` calls for parameter names.
fn with_parameter_name_attribute(t: TypeId, name: Name) -> TypeId {
    let mut attrs = t.attrs().clone();
    attrs.flags |= attr_flags::PARAMETER_NAME;
    attrs.parameter_name = Some(name);
    t.with_attrs(attrs)
}

fn error_kind(d: &ConeDiag, qualifier: &[QualifierPart]) -> ErrorKind {
    let q = qualifier.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(".");
    match d {
        ConeDiag::UnresolvedTypeQualifier(_) => ErrorKind::UnresolvedType(q.into()),
        other => ErrorKind::Other(format!("{other:?}: {q}").into()),
    }
}

/// `smallestUnresolvablePrefix`.
fn smallest_unresolvable_prefix(parts: &[(Name, Source)], resolved_count: usize) -> SmallVec<[(Name, Source); 2]> {
    let total = parts.len();
    let unresolved = total - resolved_count.min(total);
    if unresolved > 1 {
        parts[..total - (unresolved - 1)].iter().copied().collect()
    } else {
        parts.iter().copied().collect()
    }
}

/// Whether a source is a real (PSI-backed, non-generated) element.
pub fn is_real(source: Source) -> bool {
    source.kind == SrcKind::Real && !source.node.is_none()
}

/// `FirTypeCandidateCollector.filterOutAmbiguousTypealiases` with the JVM
/// `classTypealiasesThatDontCauseAmbiguity` (`kotlin.jvm.Throws` -> `kotlin.Throws`): when both
/// the class and its alias are found (default imports `kotlin.*` and `kotlin.jvm.*`), the alias
/// is dropped.
pub(crate) fn filter_out_ambiguous_typealiases<T>(candidates: &mut Vec<T>, class_id: impl Fn(&T) -> Option<ClassId>) {
    if candidates.len() <= 1 {
        return;
    }
    let throws = ktrs_sema::class_id!("kotlin/jvm/Throws");
    let throws_alias = ktrs_sema::class_id!("kotlin/Throws");
    if candidates.iter().any(|c| class_id(c) == Some(throws)) {
        candidates.retain(|c| class_id(c) != Some(throws_alias));
    }
}

/// The applicability `FirTypeCandidateCollector.processCandidate` gives a class-like symbol.
fn class_applicability(r: &Resolver, session: SessionId, file: FileId, containing_classes: &[ClassSymbol], c: ClassSymbol) -> Applicability {
    if r.is_deprecation_level_hidden(c) {
        Applicability::Hidden
    } else if !visibility::is_class_visible(r, session, file, containing_classes, c) {
        Applicability::VisibilityError
    } else {
        Applicability::Resolved
    }
}

/// `FirTypeCandidateCollector` over the classifiers a scope offers for a constructor call
/// (`getFirstClassifierOrNull`), each with a payload (its substitutor).
pub(crate) struct ClassCandidateCollector<T> {
    candidates: Vec<(ClassSymbol, T)>,
    applicability: Option<Applicability>,
}

impl<T> ClassCandidateCollector<T> {
    pub(crate) fn new() -> Self {
        ClassCandidateCollector { candidates: Vec::new(), applicability: None }
    }

    pub(crate) fn process(&mut self, r: &Resolver, session: SessionId, file: FileId, containing_classes: &[ClassSymbol], c: ClassSymbol, payload: T) {
        let applicability = class_applicability(r, session, file, containing_classes, c);
        if self.applicability.is_none_or(|a| applicability > a) {
            self.applicability = Some(applicability);
            self.candidates.clear();
        }
        if Some(applicability) == self.applicability && !self.candidates.iter().any(|(k, _)| *k == c) {
            self.candidates.push((c, payload));
        }
    }

    /// `getResult().resolvedCandidateOrNull()`: the single candidate of the best applicability,
    /// `None` when there is none or they are ambiguous.
    pub(crate) fn single(mut self) -> Option<(ClassSymbol, T)> {
        filter_out_ambiguous_typealiases(&mut self.candidates, |(c, _)| Some(c.class_id()));
        match self.candidates.len() {
            1 => self.candidates.pop(),
            _ => None,
        }
    }
}
