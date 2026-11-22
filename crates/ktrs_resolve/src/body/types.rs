//! Type refs of body arenas (`FirAbstractBodyResolveTransformerDispatcher.transformTypeRef`):
//! resolved with the classifier scopes of the current tower position and stored in
//! `TypeRef::ty`; diagnostics of error type refs go to the resolved body.

use ktrs_sema::hir::{TypeRefId, TypeRefKind};
use ktrs_sema::types::TypeId;

use crate::type_resolver::{TypeResolutionConfiguration, TypeResolver};

use super::transformer::BodyResolver;

impl BodyResolver {
    /// Resolves a type ref of the current arena; `None` for implicit type refs.
    pub fn resolve_type_ref_in_body(&mut self, id: TypeRefId) -> Option<TypeId> {
        self.resolve_type_ref_impl(id, false, false)
    }

    /// `withBareTypes { transformTypeRef }` (`is`/`as` right-hand sides).
    pub fn resolve_type_ref_in_body_with_bare_types(&mut self, id: TypeRefId) -> Option<TypeId> {
        self.resolve_type_ref_impl(id, true, false)
    }

    /// `withBareTypes { withIsOperandOfIsOperator { transformTypeRef } }` (the type of `is`/`!is`).
    pub fn resolve_type_ref_of_is_operator(&mut self, id: TypeRefId) -> Option<TypeId> {
        self.resolve_type_ref_impl(id, true, true)
    }

    fn resolve_type_ref_impl(&mut self, id: TypeRefId, bare: bool, is_operand: bool) -> Option<TypeId> {
        if self.body_id.is_none() {
            panic!("type ref {id:?} of the file arena resolved by body resolution");
        }
        let tr = self.arena.type_ref(id);
        if let Some(t) = tr.ty {
            return Some(t);
        }
        if matches!(tr.kind, TypeRefKind::Implicit) {
            return None;
        }
        let scopes = self.context.current_classifier_scopes();
        if let TypeRefKind::Generated { class, args } = &tr.kind {
            if let Some(local) = self.local_class_of_generated_type(*class, &scopes) {
                let args = args.clone();
                let args: Option<ktrs_sema::types::Args> = args.into_iter().map(|a| self.resolve_type_ref_impl(a, bare, is_operand).map(ktrs_sema::types::Projection::Invariant)).collect();
                let t = TypeId::class(local.class_id(), args?, false);
                self.arena.type_refs[id.idx()].ty = Some(t);
                return Some(t);
            }
        }
        let classes = self.context.containing_class_declarations.clone();
        let (resolved, diagnostics, annotation_classes) = {
            let mut resolver = TypeResolver::for_body(self.r, self.session, self.file_idx, &self.arena, &self.local_symbols);
            resolver.bare_types_allowed = bare;
            resolver.is_operand_of_is_operator = is_operand;
            let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &classes };
            let r = resolver.resolve_type_ref(cfg, id);
            (r, std::mem::take(&mut resolver.diagnostics), std::mem::take(&mut resolver.type_annotation_classes))
        };
        // `annotationTypeRef.coneType` of the type annotations.
        for (a, class) in annotation_classes {
            let e = &mut self.arena.exprs[a.idx()];
            if e.ty.is_none() {
                e.ty = Some(TypeId::class(class, ktrs_sema::types::Args::new(), false));
            }
        }
        let real = self.arena.type_ref(id).source.is_real();
        if real {
            self.diagnostics.extend(diagnostics);
        }
        let t = resolved.map(|r| r.ty);
        if let Some(t) = t {
            self.arena.type_refs[id.idx()].ty = Some(t);
        }
        // `transformTypeRef`: `resolvedTypeRef.transformAnnotations(...)`.
        // Not those of the copies the raw builder makes of a type ref (the constructed type of a
        // delegated constructor call is the supertype ref, whose annotations are the class's).
        if !self.defer_type_annotations && real {
            let mut annotations = Vec::new();
            super::declarations::type_ref_annotations(&|t| self.arena.type_ref(t), id, &mut annotations);
            self.transform_type_annotations(annotations);
        }
        t
    }

    /// Resolves annotation calls of type refs (or receivers, type parameters) of the current arena.
    pub(super) fn transform_type_annotations(&mut self, annotations: Vec<ktrs_sema::hir::ExprId>) {
        let old = std::mem::replace(&mut self.defer_type_annotations, false);
        for a in annotations {
            if matches!(self.arena.expr(a).kind, ktrs_sema::hir::ExprKind::AnnotationCall { .. }) {
                self.transform_expr(a, super::mode::ResolutionMode::ContextIndependent);
            }
        }
        self.defer_type_annotations = old;
    }

    /// The local class a generated type ref names: the one visible in `scopes` (the innermost
    /// declaration of that name), else the last one created.
    fn local_class_of_generated_type(&self, class: ktrs_sema::name::ClassId, scopes: &[crate::scopes::Scope]) -> Option<ktrs_sema::symbols::ClassSymbol> {
        if !class.is_local() {
            return None;
        }
        let candidates = self.local_classes_by_hir_id.get(&class)?;
        let visible = scopes.iter().find_map(|s| match s {
            crate::scopes::Scope::LocalClassifiers(classes) => classes.iter().map(|(_, c)| *c).find(|c| candidates.contains(c)),
            _ => None,
        });
        visible.or_else(|| candidates.last().copied())
    }
}
