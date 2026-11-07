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
        self.resolve_type_ref_impl(id, false)
    }

    /// `withBareTypes { transformTypeRef }` (`is`/`as` right-hand sides).
    pub fn resolve_type_ref_in_body_with_bare_types(&mut self, id: TypeRefId) -> Option<TypeId> {
        self.resolve_type_ref_impl(id, true)
    }

    fn resolve_type_ref_impl(&mut self, id: TypeRefId, bare: bool) -> Option<TypeId> {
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
        let classes = self.context.containing_class_declarations.clone();
        let (resolved, diagnostics) = {
            let mut resolver = TypeResolver::for_body(self.r, self.session, self.file_idx, &self.arena, &self.local_symbols);
            resolver.bare_types_allowed = bare;
            let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &classes };
            let r = resolver.resolve_type_ref(cfg, id);
            (r, std::mem::take(&mut resolver.diagnostics))
        };
        let real = self.arena.type_ref(id).source.is_real();
        if real {
            self.diagnostics.extend(diagnostics);
        }
        let t = resolved.map(|r| r.ty)?;
        self.arena.type_refs[id.idx()].ty = Some(t);
        Some(t)
    }
}
