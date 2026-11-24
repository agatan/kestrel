//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! FirDeclarationsResolveTransformer.kt (and the `with*`/`for*` functions of
//! BodyResolveContext.kt it uses) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust.
//!
//! Declarations are addressed by `DeclRef`: `File` for non-local declarations (their symbols
//! come from the source provider, their headers from the TYPES phase, each executable body is a
//! separate arena resolved with [`BodyResolver::with_body`]), `Local` for declarations of the
//! current arena (their symbols and headers are created here).
//!
//! Not ported: scripts, REPL, code fragments, header mode, contract resolution (contracts are
//! resolved by the DFA module from the raw description), plugin status transformers.

use ktrs_sema::hir::{
    AnonymousFunctionDecl, ClassKind, Code, DeclId, DeclKind, DeclRef, ExprId, ExprKind, InlineStatus, ResolvedAnonymousFunction, Stmt, TypeRefKind,
    ValueParameterKind,
};
use ktrs_sema::name::Name;
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, Signature, ValueParam};
use ktrs_sema::types::{attr_flags, Args, Attrs, ErrorKind, Projection, TypeId, TypeKind};

use super::mode::ResolutionMode;
use crate::tower_data::{FirLocalScope, FirTowerDataElement, TowerScope};

use super::cone::ConeDiagnostic;
use super::context::{CallableContainerKind, Container, TowerDataMode};
use super::transformer::BodyResolver;
use super::{BodyPhase, LocalSymbol};

/// Resolves the bodies of a file: IMPLICIT_TYPES (`implicit_type_only`) or BODY_RESOLVE.
pub fn resolve_file(phase: &'static BodyPhase, session: ktrs_sema::symbols::SessionId, file_idx: u32, implicit_type_only: bool) {
    let mut t = BodyResolver::new(phase, session, file_idx, implicit_type_only);
    t.transform_file();
}

impl BodyResolver {
    // ------------------------------------------------------------------ file

    /// `withFile`: the importing scopes of the file.
    pub fn enter_file(&mut self) {
        let scopes = crate::scopes::file_scopes(self.r, self.session, self.file_idx).scopes.clone();
        let elements: Vec<FirTowerDataElement> = scopes.iter().rev().map(|s| FirTowerDataElement::of_scope(TowerScope::Classifier(s.clone()), false)).collect();
        self.context.file_imports_scope = scopes;
        self.context.add_non_local_tower_data_elements(&elements);
        self.context.containers.push(Container::File);
    }

    /// `transformFile`.
    pub fn transform_file(&mut self) {
        self.enter_file();
        let build = !self.implicit_type_only;
        self.with_dfa(|d, h| d.enter_file(h, build));
        if !self.implicit_type_only {
            let annotations = self.file.file_annotations.clone();
            self.transform_file_annotations(&annotations);
        }
        for d in self.file.declarations.clone() {
            self.transform_declaration(DeclRef::File(d));
        }
        self.with_dfa(|d, h| {
            let g = d.exit_file(h);
            h.record_unreachable_code(&d.graph_builder.cfg, None, g);
            h.cfa_file_completed(&d.graph_builder.cfg, g);
        });
    }

    /// Resolves annotation calls of non-local declarations: a copy of the call is resolved in
    /// its argument arena (`ResolvedBody::annotation_call`); the call stays in the file arena.
    pub fn transform_file_annotations(&mut self, annotations: &[ExprId]) {
        let classes = self.r.session(self.session).annotation_classes[self.file_idx as usize].get();
        for &a in annotations {
            let call = self.file.expr(a);
            let ExprKind::AnnotationCall { arguments, arguments_body, type_ref, error, type_arguments, .. } = &call.kind else { continue };
            // An unresolved annotation type is reported on the type
            // (`ConeUnreportedDuplicateDiagnostic`): only its arguments are resolved. So are those
            // of a call with type arguments (their type refs are header type refs of the file
            // arena, not resolved here).
            let class = classes.and_then(|m| m.get(&a)).copied().filter(|_| error.is_none() && type_arguments.is_empty());
            if class.is_none() && arguments.is_empty() {
                continue;
            }
            let body = *arguments_body;
            let root = match arguments.first() {
                Some(first) => first.expr,
                // The copy of the call is the only expression of the arena.
                None => ExprId::new(self.file.body(body).exprs.len() as u32),
            };
            let call = call.clone();
            let type_ref = self.file.type_ref(*type_ref).clone();
            self.with_annotation_arguments_body(Code { body, root }, |this, root| {
                let old = std::mem::replace(&mut this.context.is_inside_annotation_context, true);
                let resolved = match class {
                    Some(class) => {
                        let ty = TypeId::class(class, Args::new(), false);
                        let type_ref = this.alloc_type_ref(ktrs_sema::hir::TypeRef { ty: Some(ty), ..type_ref });
                        let mut kind = call.kind;
                        if let ExprKind::AnnotationCall { type_ref: t, .. } = &mut kind {
                            *t = type_ref;
                        }
                        let copy = this.alloc(call.source, kind, Some(ty));
                        Some(this.resolve_and_complete_annotation_call(copy, ty))
                    }
                    None => {
                        let exprs: Vec<ExprId> = arguments_of(&call.kind);
                        this.transform_annotation_call_arguments(&exprs);
                        None
                    }
                };
                this.context.is_inside_annotation_context = old;
                (resolved.filter(|_| root.idx() >= this.file.body(body).exprs.len()).unwrap_or(root), resolved)
            });
        }
    }

    fn annotations_of(&self, r: DeclRef) -> Vec<ExprId> {
        self.decl(r).annotations.to_vec()
    }

    /// Resolves annotations of a declaration: arenas of non-local annotation arguments, or the
    /// annotation calls of a local declaration.
    fn transform_declaration_annotations(&mut self, r: DeclRef) {
        if self.implicit_type_only {
            return;
        }
        let annotations = self.annotations_of(r);
        match r {
            DeclRef::File(d) => {
                self.transform_file_annotations(&annotations);
                // `FirAnnotationArgumentsTransformer` also resolves the annotations of the
                // declaration's type refs, receiver and type parameters.
                let file = self.file;
                let in_header = header_type_annotations(file.decl(d), &|d| file.decl(d), &|t| file.type_ref(t));
                if !in_header.is_empty() {
                    self.transform_file_annotations(&in_header);
                }
            }
            DeclRef::Local(d) => self.transform_local_declaration_annotations(d),
        }
    }

    /// The annotations of a local declaration, of its type parameters, receiver and header type
    /// refs.
    fn transform_local_declaration_annotations(&mut self, d: DeclId) {
        self.transform_local_annotations(d);
        // `transformTypeParameter`: the annotations of the type parameters of a local
        // class or callable.
        let type_parameters: Vec<DeclId> = match &self.arena.decls[d.idx()].kind {
            DeclKind::Class(c) => c.type_parameters.to_vec(),
            DeclKind::Function(f) => f.type_parameters.to_vec(),
            DeclKind::Property(p) => p.type_parameters.to_vec(),
            _ => Vec::new(),
        };
        for p in type_parameters {
            self.transform_local_annotations(p);
        }
        // The annotations of the receiver and of the header type refs (those resolved
        // while the signature was prepared were deferred to here).
        let in_header = header_type_annotations(self.arena.decl(d), &|d| self.arena.decl(d), &|t| self.arena.type_ref(t));
        self.transform_type_annotations(in_header);
    }

    fn transform_local_annotations(&mut self, d: DeclId) {
        let annotations = self.arena.decls[d.idx()].annotations.to_vec();
        let mut out = Vec::with_capacity(annotations.len());
        for a in annotations {
            out.push(self.transform_expr(a, ResolutionMode::ContextIndependent));
        }
        self.arena.decls[d.idx()].annotations = out.into();
    }

    /// `transformDeclaration` dispatch.
    pub fn transform_declaration(&mut self, r: DeclRef) {
        match &self.decl(r).kind {
            DeclKind::Class(_) => self.transform_regular_class(r),
            DeclKind::AnonymousObject(_) => {
                let _ = self.transform_anonymous_object_decl(r);
            }
            // A nested type alias is static: its annotations do not see the instance members of
            // the containing class (as those of a nested class), unless it is `inner`.
            DeclKind::TypeAlias { .. } => match r {
                DeclRef::File(_) if !self.decl(r).modifiers.has(ktrs_sema::hir::Modifiers::INNER) => {
                    let sym = self.class_symbol_of(r);
                    self.with_switched_tower_data_mode_for_static_nested_class(sym, |this| this.transform_declaration_annotations(r))
                }
                _ => self.transform_declaration_annotations(r),
            },
            DeclKind::Function(_) => self.transform_named_function(r),
            DeclKind::Constructor(_) => self.transform_constructor(r),
            DeclKind::Property(_) => self.transform_property(r),
            DeclKind::EnumEntry { .. } => self.transform_enum_entry(r),
            DeclKind::AnonymousInitializer { .. } => self.transform_anonymous_initializer(r),
            DeclKind::Field { .. } => self.transform_field(r),
            DeclKind::DanglingModifierList { .. } => self.transform_declaration_annotations(r),
            DeclKind::PropertyAccessor(_) | DeclKind::BackingField { .. } | DeclKind::ValueParameter(_) | DeclKind::TypeParameter(_) | DeclKind::AnonymousFunction(_) => {}
        }
    }

    /// A local declaration statement of the current arena.
    pub fn transform_local_declaration(&mut self, d: DeclId, _mode: ResolutionMode) {
        let r = DeclRef::Local(d);
        match &self.arena.decls[d.idx()].kind {
            DeclKind::Class(_) => self.transform_regular_class(r),
            DeclKind::TypeAlias { .. } => {}
            DeclKind::Function(_) => self.transform_named_function(r),
            DeclKind::Property(_) => self.transform_property(r),
            _ => self.transform_declaration(r),
        }
    }

    /// Runs `f` on a body: in place for a local body (code of the current arena), on its own
    /// arena otherwise. Returns the type of the resolved root.
    pub fn resolve_code(&mut self, code: Code, f: impl FnOnce(&mut Self, ExprId) -> ExprId) -> (Option<TypeId>, ExprId) {
        if Some(code.body) == self.body_id {
            let root = f(self, code.root);
            (self.ty(root), root)
        } else if self.deferred_publication.is_some() {
            let (root, resolved) = self.with_private_body(code, f);
            let resolved = super::ResolvedBody { root, ..resolved };
            let ty = resolved.arena.expr(root).ty;
            self.deferred_publication.as_mut().expect("deferring").push(resolved);
            (ty, root)
        } else {
            let rb = self.with_body(code, f);
            (rb.arena.expr(rb.root).ty, rb.root)
        }
    }

    // ------------------------------------------------------------------ classes

    fn class_symbol_of(&mut self, r: DeclRef) -> ClassSymbol {
        match r {
            DeclRef::File(d) => self.file_class(d),
            DeclRef::Local(d) => {
                let outer = match self.context.containers.last() {
                    Some(Container::Class { symbol, decl, .. }) if decl.body == self.body_id && decl.body.is_some() => Some(symbol.class_id()),
                    _ => None,
                };
                let sym = self.create_local_class_symbol(d, outer);
                // The class is in its local scope while its supertypes are resolved
                // (`class Node : Comparable<Node>`).
                self.context.store_class_or_typealias_if_not_nested(self.decl(r).name, sym);
                self.resolve_local_class_supertypes(d);
                sym
            }
        }
    }

    /// `transformRegularClass`.
    pub fn transform_regular_class(&mut self, r: DeclRef) {
        if matches!(r, DeclRef::Local(_)) && self.implicit_type_only {
            return self.with_full_resolution(|this| this.transform_regular_class(r));
        }
        let sym = self.class_symbol_of(r);
        let DeclKind::Class(c) = self.decl(r).kind.clone() else { unreachable!() };
        let is_local = matches!(r, DeclRef::Local(_));
        if is_local {
            self.resolve_local_class_member_headers(r, sym);
        }
        self.with_containing_class(sym, |this| {
            if is_local || !this.implicit_type_only {
                this.with_switched_tower_data_mode_for_static_nested_class(sym, |this| this.transform_declaration_annotations(r));
            }
            // `forRegularClassBody`
            let label = this.decl(r).name;
            let primary = this.primary_constructor_parameter_scopes(r, &c.declarations);
            this.with_switched_tower_data_mode_for_static_nested_class(sym, |this| {
                this.with_scopes_for_class(sym, Some(label), primary, |this| {
                    let key = this.decl_ref_key(r);
                    let build = !this.implicit_type_only;
                    let cfa_mark = this.cfa_mark();
                    this.with_dfa(|d, h| d.enter_class(h, key, build));
                    this.with_container(Container::Class { symbol: sym, decl: key, is_anonymous_object: false }, |this| {
                        let jumps = is_local.then(|| this.enter_local_class_body(&c.declarations));
                        for &m in &c.declarations {
                            if is_local && this.is_jumped_local_member(m) {
                                continue;
                            }
                            this.transform_member(r, m);
                        }
                        if let Some(keys) = jumps {
                            this.exit_local_class_body(keys);
                        }
                    });
                    this.with_dfa(|d, h| {
            if let Some(r) = d.exit_class(h, key) {
                h.record_unreachable_code(&d.graph_builder.cfg, Some(key), Some(r.member_graph));
                h.record_unreachable_code(&d.graph_builder.cfg, Some(key), r.static_graph);
                h.cfa_class_completed(&d.graph_builder.cfg, key, sym, &r, cfa_mark);
            }
        });
                })
            })
        });
    }

    /// A member of a local class or anonymous object (`Computing` status for its implicit type:
    /// other members may ask for it before it is transformed).
    fn is_local_class_member(&self, r: DeclRef) -> bool {
        matches!(r, DeclRef::Local(_)) && matches!(self.context.container_if_any(), Some(Container::Class { .. }))
    }

    /// A member declaration of a class (same arena as the class).
    fn transform_member(&mut self, class: DeclRef, m: DeclId) {
        let mr = match class {
            DeclRef::File(_) => DeclRef::File(m),
            DeclRef::Local(_) => DeclRef::Local(m),
        };
        self.transform_declaration(mr);
    }

    /// `scopesWithPrimaryConstructorParameters` (pure parameters, all parameters).
    pub(super) fn primary_constructor_parameter_scopes(&mut self, class: DeclRef, members: &[DeclId]) -> Option<(FirLocalScope, FirLocalScope)> {
        let ctor = members.iter().copied().find(|m| matches!(&self.decl(self.same_arena(class, *m)).kind, DeclKind::Constructor(_)))?;
        let cr = self.same_arena(class, ctor);
        let DeclKind::Constructor(c) = self.decl(cr).kind.clone() else { unreachable!() };
        if !c.is_primary {
            return None;
        }
        let mut pure = FirLocalScope::new();
        let mut all = FirLocalScope::new();
        for p in c.value_parameters {
            let pr = self.same_arena(class, p);
            let name = self.decl(pr).name;
            let Some(sym) = self.value_parameter_symbol(pr) else { continue };
            all = all.store_variable(name, sym);
            let DeclKind::ValueParameter(vp) = &self.decl(pr).kind else { continue };
            if vp.val_or_var.is_none() {
                pure = pure.store_variable(name, sym);
            }
        }
        Some((pure, all))
    }

    fn same_arena(&self, r: DeclRef, d: DeclId) -> DeclRef {
        match r {
            DeclRef::File(_) => DeclRef::File(d),
            DeclRef::Local(_) => DeclRef::Local(d),
        }
    }

    /// The symbol of a value parameter (created for local declarations).
    pub fn value_parameter_symbol(&mut self, r: DeclRef) -> Option<CallableSymbol> {
        match r {
            DeclRef::File(d) => match self.file_decl_symbol(d) {
                Some(crate::source_provider::DeclSymbol::Callable(c)) => Some(c),
                _ => None,
            },
            DeclRef::Local(d) => {
                let name = self.arena.decls[d.idx()].name;
                Some(self.create_local_variable_symbol(d, name, CallableKind::ValueParameter))
            }
        }
    }

    /// `transformAnonymousObject` for the declaration of an object expression or enum entry
    /// body.
    pub fn transform_anonymous_object(&mut self, decl: DeclId, _mode: ResolutionMode) -> ClassSymbol {
        self.with_full_resolution(|this| this.transform_anonymous_object_decl(DeclRef::Local(decl)))
    }

    /// `withFullBodyResolve` (`implicitTypeOnly = false`): function, accessor and lambda bodies
    /// and local classes (`runContractAndBodiesResolutionForLocalClass`) are resolved completely,
    /// also while an implicit type is being computed, as the body is published with the
    /// enclosing declaration and not resolved again. Local declarations with explicit types
    /// inside them are therefore transformed and stored in the local scope.
    fn with_full_resolution<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let old = std::mem::replace(&mut self.implicit_type_only, false);
        let r = f(self);
        self.implicit_type_only = old;
        r
    }

    fn transform_anonymous_object_decl(&mut self, r: DeclRef) -> ClassSymbol {
        let DeclRef::Local(d) = r else { panic!("anonymous object in the file arena") };
        let sym = self.create_local_class_symbol(d, None);
        self.resolve_local_class_supertypes(d);
        // The annotations of the supertype refs.
        self.transform_declaration_annotations(r);
        self.resolve_local_class_member_headers(r, sym);
        let DeclKind::AnonymousObject(c) = self.decl(r).kind.clone() else { unreachable!() };
        self.with_containing_class(sym, |this| {
            this.with_scopes_for_class(sym, None, None, |this| {
                let key = this.decl_ref_key(r);
                let build = !this.implicit_type_only;
                let cfa_mark = this.cfa_mark();
                this.with_dfa(|d, h| d.enter_class(h, key, build));
                this.with_container(Container::Class { symbol: sym, decl: key, is_anonymous_object: true }, |this| {
                    let jumps = this.enter_local_class_body(&c.declarations);
                    for &m in &c.declarations {
                        if !this.is_jumped_local_member(m) {
                            this.transform_declaration(DeclRef::Local(m));
                        }
                    }
                    this.exit_local_class_body(jumps);
                });
                this.with_dfa(|d, h| {
            if let Some(r) = d.exit_class(h, key) {
                h.record_unreachable_code(&d.graph_builder.cfg, Some(key), Some(r.member_graph));
                h.record_unreachable_code(&d.graph_builder.cfg, Some(key), r.static_graph);
                h.cfa_class_completed(&d.graph_builder.cfg, key, sym, &r, cfa_mark);
            }
        });
            })
        });
        sym
    }

    /// The TYPES phase for the members of a local class: signatures and explicit return types.
    fn resolve_local_class_member_headers(&mut self, r: DeclRef, sym: ClassSymbol) {
        let (DeclKind::Class(c) | DeclKind::AnonymousObject(c)) = self.decl(r).kind.clone() else { return };
        self.with_scopes_for_class(sym, None, None, |this| {
            // SUPERTYPES of all nested classes before the member headers (TYPES): a member or a
            // nested class may refer to a nested class declared after it.
            for &m in &c.declarations {
                if matches!(this.decl(DeclRef::Local(m)).kind, DeclKind::Class(_)) {
                    this.resolve_local_class_supertypes(m);
                }
            }
            for &m in &c.declarations {
                let mr = DeclRef::Local(m);
                match &this.decl(mr).kind {
                    DeclKind::Function(_) | DeclKind::Property(_) | DeclKind::Constructor(_) => this.prepare_local_callable_signature(m, Some(sym)),
                    DeclKind::EnumEntry { .. } => {
                        if let Some(LocalSymbol::Callable(s)) = this.local_symbol(m) {
                            let _ = s.data().return_type.set(crate::member_scopes::default_type(sym));
                        }
                    }
                    // `runAllPhasesForLocalClassLikeDeclarations` covers the nested classes too:
                    // members may use them before their declaration is transformed.
                    DeclKind::Class(_) => {
                        if let Some(LocalSymbol::Class(nested)) = this.local_symbol(m) {
                            this.resolve_local_class_member_headers(mr, nested);
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    // ------------------------------------------------------------------ callables

    /// `prepareSignatureForBodyResolve` of a local callable: creates the symbols of its value
    /// parameters and stores the resolved signature and explicit return type in its symbol.
    pub fn prepare_local_callable_signature(&mut self, d: DeclId, owner_class: Option<ClassSymbol>) {
        let sym = self.create_local_function_symbol(d, owner_class.map(|c| c.class_id()), owner_class.is_some());
        if sym.data().signature.get().is_some() {
            return;
        }
        let decl = self.arena.decls[d.idx()].clone();
        let (tps, receiver, context_params, value_params, return_type) = match &decl.kind {
            DeclKind::Function(f) => (f.type_parameters.clone(), f.receiver.clone(), f.context_parameters.clone(), f.value_parameters.clone(), Some(f.return_type)),
            DeclKind::Property(p) => (p.type_parameters.clone(), p.receiver.clone(), p.context_parameters.clone(), Default::default(), Some(p.return_type)),
            DeclKind::Constructor(c) => (Default::default(), None, c.context_parameters.clone(), c.value_parameters.clone(), None),
            _ => return,
        };
        let tp_ids: Vec<_> = sym.data().type_parameters.to_vec();
        let deferred = std::mem::replace(&mut self.defer_type_annotations, true);
        let ret = self.with_type_parameters_of(&tp_ids, |this| {
            this.resolve_local_type_parameter_bounds(&tps);
            let receiver_type = receiver.as_ref().and_then(|r| this.resolve_type_ref_in_body(r.type_ref));
            let context_parameters = context_params.iter().map(|p| this.local_value_param(*p)).collect();
            let value_parameters = value_params.iter().map(|p| this.local_value_param(*p)).collect();
            let _ = sym.data().signature.set(Signature { receiver: receiver_type, context_parameters, value_parameters });
            return_type.and_then(|t| this.resolve_type_ref_in_body(t))
        });
        self.defer_type_annotations = deferred;
        match &decl.kind {
            DeclKind::Constructor(_) => {
                if let Some(c) = owner_class {
                    let _ = sym.data().return_type.set(crate::member_scopes::default_type(c));
                }
            }
            _ => {
                if let Some(t) = ret {
                    let _ = sym.data().return_type.set(t);
                }
            }
        }
        if let DeclKind::Property(p) = &decl.kind {
            if let Some(t) = ret {
                self.store_property_type_in_accessors(DeclRef::Local(d), p.getter, p.setter, t);
            }
        }
        if let Some(class) = owner_class {
            self.resolve_local_override_status(d, sym, class);
        }
    }

    /// `FirStatusResolver.resolveStatus` for an overriding member function of a local class or
    /// anonymous object: the declared status plus `MODIFIERS_FROM_OVERRIDDEN` (`operator`, `infix`)
    /// of the supertype members it overrides, so that `object : ReadOnlyProperty<..> { override fun
    /// getValue(..) }` is a delegate and `object : Comparable<T> { override fun compareTo(..) }`
    /// supports `<`. The symbol's status is unset until here; the override check runs on a copy
    /// with the declared status.
    fn resolve_local_override_status(&mut self, d: DeclId, sym: CallableSymbol, class: ClassSymbol) {
        use ktrs_sema::symbols::status_flags as sf;
        if sym.data().status.get().is_some() {
            return;
        }
        let modifiers = self.arena.decls[d.idx()].modifiers;
        let mut status = super::locals::local_status(modifiers, true, None);
        if let Some(modality) = self.local_member_default_modality(&self.arena.decls[d.idx()].clone(), Some(class)) {
            status.modality = modality;
        }
        let data = sym.data();
        let mut probe_data = ktrs_sema::symbols::CallableData::new(CallableKind::Function, data.id, data.origin);
        probe_data.dispatch_class = data.dispatch_class;
        probe_data.type_parameters = data.type_parameters.clone();
        let _ = probe_data.status.set(status);
        let _ = probe_data.signature.set(data.signature.get().expect("signature of a local member").clone());
        if let Some(t) = data.return_type.get() {
            let _ = probe_data.return_type.set(*t);
        }
        let _ = probe_data.annotations.set(Box::new([]));
        let probe = CallableSymbol::alloc(probe_data);
        let ss = self.phase.call_session(self.session).scope_session;
        let name = data.id.name;
        for supertype in ss.lookup_super_types(class, true) {
            let Some(scope) = ss.scope_for_supertype(supertype, class) else { continue };
            scope.process_functions_by_name(name, &mut |base| {
                use crate::member_scopes::override_checker::OverrideChecker;
                if ss.intersection_override_checker.is_overridden_function(probe, base) {
                    status.flags |= crate::member_scopes::status(base).flags & (sf::OPERATOR | sf::INFIX);
                }
            });
        }
        let _ = sym.data().status.set(status);
    }

    /// A value parameter of a local function: symbol, resolved type (array type for varargs).
    fn local_value_param(&mut self, p: DeclId) -> ValueParam {
        let decl = self.arena.decls[p.idx()].clone();
        let DeclKind::ValueParameter(vp) = &decl.kind else { panic!("value parameter expected") };
        let sym = self.create_local_variable_symbol(p, decl.name, CallableKind::ValueParameter);
        let declared = self.resolve_type_ref_in_body(vp.type_ref);
        let ty = declared.unwrap_or_else(|| TypeId::error(ErrorKind::Other("value parameter without type".into())));
        let (ty, vararg_element) = if vp.is_vararg {
            let element = self.fully_expanded_type(ty);
            (crate::phases::types::create_array_type(Projection::Out(element)), Some(ty))
        } else {
            (ty, None)
        };
        if declared.is_some() {
            let _ = sym.data().return_type.set(ty);
        }
        ValueParam {
            name: decl.name,
            ty,
            vararg_element,
            has_default: vp.default_value.is_some(),
            is_crossinline: vp.is_crossinline,
            is_noinline: vp.is_noinline,
            symbol: Some(sym),
        }
    }

    fn callable_symbol_of(&mut self, r: DeclRef) -> CallableSymbol {
        match r {
            DeclRef::File(d) => self.file_callable(d),
            DeclRef::Local(d) => {
                let owner = match self.context.containers.last() {
                    Some(Container::Class { symbol, .. }) => Some(*symbol),
                    _ => None,
                };
                if self.local_symbol(d).is_none() {
                    self.prepare_local_callable_signature(d, owner);
                }
                match self.local_symbol(d) {
                    Some(LocalSymbol::Callable(c)) => c,
                    other => panic!("local callable {d:?} has symbol {other:?}"),
                }
            }
        }
    }

    /// The value parameters of a function as (decl, symbol, type).
    fn parameters_of(&mut self, owner: DeclRef, params: &[DeclId]) -> Vec<(DeclRef, Name, CallableSymbol)> {
        params
            .iter()
            .filter_map(|p| {
                let pr = self.same_arena(owner, *p);
                let name = self.decl(pr).name;
                self.value_parameter_symbol(pr).map(|s| (pr, name, s))
            })
            .collect()
    }

    /// `transformNamedFunction`.
    pub fn transform_named_function(&mut self, r: DeclRef) {
        let DeclKind::Function(f) = self.decl(r).kind.clone() else { unreachable!() };
        let has_implicit_type = matches!(self.type_ref_kind(r, f.return_type), TypeRefKind::Implicit);
        if !has_implicit_type && self.implicit_type_only {
            return;
        }
        let sym = self.callable_symbol_of(r);
        // A body completed while inferring the return type does not complete its
        // parameter defaults. Like FIR's transformFunctionContent, resolve the
        // signature content in the full pass; resolve_code reuses the completed body.
        let name = self.decl(r).name;
        if matches!(r, DeclRef::Local(_)) && !matches!(self.context.container_if_any(), Some(Container::Class { .. })) {
            self.context.store_function(name, sym);
        }
        // A local function calling itself while its return type is inferred sees the recursion
        // error type too (`fun f() = f()`: TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM).
        let computing = has_implicit_type;
        let _guard = computing.then(|| super::implicit::ComputingGuard::enter(sym));
        let tps: Vec<_> = sym.data().type_parameters.to_vec();
        let key = self.decl_ref_key(r);
        let cfa_mark = self.cfa_mark();
        // A body published by the IMPLICIT_TYPES phase was analyzed there (see `cfa`).
        let cfa_body_is_published = matches!(r, DeclRef::File(_)) && f.body.is_some_and(|b| self.phase.resolved(self.file.id, b.body).is_some());
        self.with_type_parameters_of(&tps, |this| {
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::Function }, |this| {
                if !this.implicit_type_only {
                    this.transform_declaration_annotations(r);
                    // The parameter annotations of non-local functions are resolved in the
                    // ANNOTATION_ARGUMENTS phase, outside the scope of the parameters; those of
                    // local functions in their body's (kotlinc 2.4 resolves `@A(x) x: T` of a
                    // local function to the parameter, KT-78002).
                    if matches!(r, DeclRef::File(_)) {
                        for &p in &f.value_parameters {
                            let pr = this.same_arena(r, p);
                            this.transform_declaration_annotations(pr);
                        }
                    }
                }
                this.for_function_body(r, sym, &f.context_parameters, &f.value_parameters, |this| {
                    this.with_dfa(|d, h| d.enter_function(h, key));
                    this.transform_value_parameter_default_values(r, &f.value_parameters, matches!(r, DeclRef::Local(_)));
                    if let Some(body) = f.body {
                        let (_, root) = this.with_full_resolution(|this| this.resolve_code(body, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent)));
                        if let DeclRef::Local(d) = r {
                            if let DeclKind::Function(fd) = &mut this.arena.decls[d.idx()].kind {
                                fd.body = Some(Code { root, ..body });
                            }
                        }
                    }
                    this.with_dfa(|d, h| {
            let g = d.exit_function(h, key);
            h.record_unreachable_code(&d.graph_builder.cfg, Some(key), g);
            if cfa_body_is_published {
                h.cfa_discard(cfa_mark);
            } else {
                h.cfa_function_completed(&d.graph_builder.cfg, key, g, cfa_mark);
            }
        });
                })
            })
        });
        if has_implicit_type && sym.data().return_type.get().is_none() {
            let t = self.implicit_return_type_from_body(r, sym, f.body, f.has_expression_body);
            let _ = sym.data().return_type.set(t);
        }
    }

    /// The type of a function's single `return` statement (`transformFunctionWithGivenSignature`),
    /// approximated (`approximateDeclarationType`).
    fn implicit_return_type_from_body(&self, r: DeclRef, sym: CallableSymbol, body: Option<Code>, _has_expression_body: bool) -> TypeId {
        let Some(code) = body else { return TypeId::error(ErrorKind::Other("empty body".into())) };
        let read = |arena: &ktrs_sema::hir::Body, root: ExprId| -> Option<TypeId> {
            let ExprKind::Block { statements } = &arena.expr(root).kind else { return None };
            let [Stmt::Expr(e)] = statements.as_slice() else { return None };
            let ExprKind::Return { result, .. } = &arena.expr(*e).kind else { return None };
            arena.expr(*result).ty
        };
        let t = match r {
            DeclRef::Local(_) => {
                let root = match &self.decl(r).kind {
                    DeclKind::Function(f) => f.body.map(|b| b.root).unwrap_or(code.root),
                    _ => code.root,
                };
                read(&self.arena, root)
            }
            DeclRef::File(_) => self.phase.resolved(self.file.id, code.body).and_then(|b| read(&b.arena, b.root)),
        };
        match t {
            Some(t) => super::implicit::approximate_declaration_type(self, sym, t, matches!(r, DeclRef::Local(_))),
            None => TypeId::error(ErrorKind::Other("empty body".into())),
        }
    }

    /// `forFunctionBody` + `withParameters`: a local scope with the context and value
    /// parameters, the extension receiver and context parameters as implicit values.
    pub(crate) fn for_function_body<R>(&mut self, r: DeclRef, sym: CallableSymbol, context_params: &[DeclId], value_params: &[DeclId], f: impl FnOnce(&mut Self) -> R) -> R {
        let label = self.decl(r).name;
        let params = self.parameters_of(r, value_params);
        let contexts = self.parameters_of(r, context_params);
        let receiver = self.signature_of(sym).and_then(|s| s.receiver);
        let context_values: Vec<(CallableSymbol, TypeId, bool)> = contexts
            .iter()
            .map(|(pr, _, s)| {
                let t = self.return_type_of(*s);
                let legacy = matches!(&self.decl(*pr).kind, DeclKind::ValueParameter(v) if v.kind == ValueParameterKind::LegacyContextReceiver);
                (*s, t, legacy)
            })
            .collect();
        self.with_tower_data_cleanup(|this| {
            this.context.add_local_scope(FirLocalScope::new());
            for (pr, name, s) in contexts.iter().chain(&params) {
                let legacy = matches!(&this.decl(*pr).kind, DeclKind::ValueParameter(v) if v.kind == ValueParameterKind::LegacyContextReceiver);
                if !legacy {
                    this.context.store_variable(*name, *s);
                }
            }
            this.with_label_and_receiver_type(Some(label), sym, receiver, &context_values, f)
        })
    }

    /// `forConstructorBody` of a secondary constructor: its parameters as a local scope.
    pub(crate) fn for_secondary_constructor_body<R>(&mut self, r: DeclRef, value_params: &[DeclId], f: impl FnOnce(&mut Self) -> R) -> R {
        let params: Vec<(Name, CallableSymbol)> = self.parameters_of(r, value_params).into_iter().map(|(_, n, s)| (n, s)).collect();
        let scope = self.constructor_parameters_scope(&params);
        self.with_tower_data_cleanup(|this| {
            this.context.add_local_scope(scope);
            f(this)
        })
    }

    /// `forConstructorParametersOrDelegatedConstructorCallChildren`: the constructor's
    /// parameters, and for secondary constructors without ImprovedResolutionInSecondaryConstructors
    /// the inaccessible (but applicable) receiver of the owning class.
    fn add_constructor_parameters_context(&mut self, is_primary: bool, owning_class: Option<ClassSymbol>, params: &[(Name, CallableSymbol)]) {
        if let Some(oc) = owning_class.filter(|_| !is_primary) {
            if !self.supports(ktrs_sema::typesystem::LanguageFeature::ImprovedResolutionInSecondaryConstructors) {
                let v = crate::tower_data::ImplicitValue::inaccessible(
                    oc,
                    crate::member_scopes::default_type(oc),
                    crate::tower_data::InaccessibleReceiverKind::SecondaryConstructor,
                    ktrs_sema::hir::Source::NONE,
                );
                self.context.add_receiver(Some(oc.class_id().short_name()), v);
            }
        }
        let scope = self.constructor_parameters_scope(params);
        self.context.add_local_scope(scope);
    }

    /// `transformValueParameter` for the default values of a function's parameters (and their
    /// annotations when `annotations`).
    fn transform_value_parameter_default_values(&mut self, owner: DeclRef, params: &[DeclId], annotations: bool) {
        if self.implicit_type_only {
            return;
        }
        // `insideAnnotationConstructorDeclaration`.
        let inside_annotation_constructor_declaration = match self.context.containers.last() {
            Some(Container::Callable { symbol, kind: CallableContainerKind::Constructor, .. }) => self.is_annotation_class_constructor(*symbol),
            _ => false,
        };
        for &p in params {
            let pr = self.same_arena(owner, p);
            let DeclKind::ValueParameter(vp) = self.decl(pr).kind.clone() else { continue };
            if annotations {
                self.transform_declaration_annotations(pr);
            }
            let Some(default) = vp.default_value else { continue };
            let expected = self.value_parameter_symbol(pr).and_then(|s| s.data().return_type.get().copied());
            let mode = match expected {
                // `arrayLiteralPosition = AnnotationParameter` (`transformValueParameter`).
                Some(t) if inside_annotation_constructor_declaration => ResolutionMode::WithExpected(crate::calls::WithExpectedType {
                    array_literal_position: Some(crate::calls::ArrayLiteralPosition::AnnotationParameter),
                    ..match ResolutionMode::with_expected_type(t) {
                        ResolutionMode::WithExpected(w) => w,
                        _ => unreachable!(),
                    }
                }),
                Some(t) => ResolutionMode::with_expected_type(t),
                None => ResolutionMode::ContextIndependent,
            };
            let pkey = self.decl_ref_key(pr);
            self.with_dfa(|d, h| d.enter_value_parameter(h, pkey));
            let (_, root) = self.resolve_code(default, |this, root| this.transform_expr(root, mode));
            self.with_dfa(|d, h| d.exit_value_parameter(h, pkey));
            if let DeclRef::Local(d) = pr {
                if let DeclKind::ValueParameter(v) = &mut self.arena.decls[d.idx()].kind {
                    v.default_value = Some(Code { root, ..default });
                }
            }
        }
    }

    /// Whether `constructor` is a constructor of an annotation class.
    fn is_annotation_class_constructor(&self, constructor: CallableSymbol) -> bool {
        constructor
            .data()
            .return_type
            .get()
            .and_then(|t| t.class_id())
            .and_then(|c| self.r.class_like(self.session, c))
            .is_some_and(|c| matches!(c.data().like, ktrs_sema::symbols::ClassLikeKind::Class(ktrs_sema::hir::ClassKind::AnnotationClass)))
    }

    /// `transformConstructor`.
    pub fn transform_constructor(&mut self, r: DeclRef) {
        if self.implicit_type_only {
            return;
        }
        let DeclKind::Constructor(c) = self.decl(r).kind.clone() else { unreachable!() };
        let sym = self.callable_symbol_of(r);
        let owning_class = self.context.containing_class_declarations.last().copied();
        let key = self.decl_ref_key(r);
        let cfa_mark = self.cfa_mark();
        // `withAnnotationContext` around the primary constructor of an annotation class
        // (`useArrayLiteralResolution()`): its default values are annotation arguments.
        let annotation_context = c.is_primary && self.use_array_literal_resolution() && self.is_annotation_class_constructor(sym);
        let old_annotation_context = self.context.is_inside_annotation_context;
        if annotation_context {
            self.context.is_inside_annotation_context = true;
        }
        // `forConstructor`
        self.with_dfa(|d, h| d.enter_function(h, key));
        self.with_tower_data_mode(TowerDataMode::ConstructorHeader, |this| {
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::Constructor }, |this| {
                this.transform_declaration_annotations(r);
                let params = this.parameters_of(r, &c.value_parameters);
                let param_scope = params.iter().map(|(_, n, s)| (*n, *s)).collect::<Vec<_>>();
                // `forConstructorParameters`
                this.with_tower_data_cleanup(|this| {
                    this.add_constructor_parameters_context(c.is_primary, owning_class, &param_scope);
                    this.transform_value_parameter_default_values(r, &c.value_parameters, true);
                });
                // `transformDelegatedConstructor`
                if let Some(call) = c.delegated_call {
                    // `forDelegatedConstructorCallChildren`
                    let (_, root) = this.with_tower_data_cleanup(|this| {
                        this.add_constructor_parameters_context(c.is_primary, owning_class, &param_scope);
                        this.resolve_code(call, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent))
                    });
                    if let DeclRef::Local(d) = r {
                        if let DeclKind::Constructor(cd) = &mut this.arena.decls[d.idx()].kind {
                            cd.delegated_call = Some(Code { root, ..call });
                        }
                    }
                }
                // `forConstructorBody`
                if let Some(body) = c.body {
                    let scope = this.constructor_parameters_scope(&params.iter().map(|(_, n, s)| (*n, *s)).collect::<Vec<_>>());
                    let run = |this: &mut Self| {
                        this.with_tower_data_cleanup(|this| {
                            this.context.add_local_scope(scope);
                            this.resolve_code(body, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent))
                        })
                    };
                    let (_, root) = if c.is_primary { run(this) } else { this.with_tower_data_mode(TowerDataMode::Regular, run) };
                    if let DeclRef::Local(d) = r {
                        if let DeclKind::Constructor(cd) = &mut this.arena.decls[d.idx()].kind {
                            cd.body = Some(Code { root, ..body });
                        }
                    }
                }
            })
        });
        self.context.is_inside_annotation_context = old_annotation_context;
        self.with_dfa(|d, h| {
            let g = d.exit_function(h, key);
            h.record_unreachable_code(&d.graph_builder.cfg, Some(key), g);
            h.cfa_function_completed(&d.graph_builder.cfg, key, g, cfa_mark);
        });
    }

    /// `transformAnonymousInitializer` (`withAnonymousInitializer`).
    pub fn transform_anonymous_initializer(&mut self, r: DeclRef) {
        if self.implicit_type_only {
            return;
        }
        let DeclKind::AnonymousInitializer { body } = self.decl(r).kind.clone() else { unreachable!() };
        self.transform_declaration_annotations(r);
        let Some(body) = body else { return };
        let key = self.decl_ref_key(r);
        let class = self.context.containing_class_declarations.last().copied();
        self.with_tower_data_cleanup(|this| {
            if let Some(scope) = this.context.regular.primary_constructor_pure_parameters_scope.clone() {
                this.context.add_local_scope(scope);
            }
            this.context.add_local_scope(FirLocalScope::new());
            if let Some(c) = class {
                let ctx = this.context.tower_data_context().add_anonymous_initializer(c);
                this.context.replace_tower_data_context(ctx);
            }
            this.with_container(Container::AnonymousInitializer(key), |this| {
                this.with_dfa(|d, h| d.enter_init_block(h, key));
                let (_, root) = this.resolve_code(body, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent));
                this.with_dfa(|d, h| d.exit_init_block(h, key));
                if let DeclRef::Local(d) = r {
                    if let DeclKind::AnonymousInitializer { body: b } = &mut this.arena.decls[d.idx()].kind {
                        *b = Some(Code { root, ..body });
                    }
                }
            })
        });
    }

    /// `transformEnumEntry` (`withEnumEntry`).
    pub fn transform_enum_entry(&mut self, r: DeclRef) {
        if self.implicit_type_only {
            return;
        }
        let DeclKind::EnumEntry { initializer, .. } = self.decl(r).kind.clone() else { unreachable!() };
        self.transform_declaration_annotations(r);
        let Some(init) = initializer else { return };
        let sym = self.callable_symbol_of(r);
        let key = self.decl_ref_key(r);
        self.with_tower_data_mode(TowerDataMode::EnumEntry, |this| {
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::EnumEntry }, |this| {
                this.with_dfa(|d, h| d.enter_enum_entry(h, key));
                this.resolve_code(init, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent));
                this.with_dfa(|d, h| d.exit_enum_entry(h, key));
            })
        });
    }

    /// `transformField` (supertype delegation fields `$$delegate_N`).
    pub fn transform_field(&mut self, r: DeclRef) {
        if self.implicit_type_only {
            return;
        }
        let DeclKind::Field { initializer, type_ref } = self.decl(r).kind.clone() else { unreachable!() };
        let expected = match r {
            DeclRef::File(d) => match self.file_decl_symbol(d) {
                Some(crate::source_provider::DeclSymbol::Callable(c)) => c.data().return_type.get().copied(),
                // A `$$delegate_N` field of a class of the file has no symbol: its type ref is the
                // delegated super type ref, already resolved with the class's super types.
                _ => self.delegated_super_type_of_file_field(d),
            },
            DeclRef::Local(_) => self.resolve_type_ref_in_body(type_ref),
        };
        let mode = match expected {
            Some(t) => ResolutionMode::with_expected_type(t),
            None => ResolutionMode::ContextIndependent,
        };
        self.with_tower_data_mode(TowerDataMode::ConstructorHeader, |this| {
            this.with_tower_data_cleanup(|this| {
                if let Some(scope) = this.context.regular.primary_constructor_all_parameters_scope.clone() {
                    this.context.add_local_scope(scope);
                }
                let key = this.decl_ref_key(r);
                this.with_dfa(|d, h| d.enter_field(h, key));
                // `withContainer(field)` of `transformField`: the field is the container of its
                // initializer, so the `val`s declared in it are local variables, not class members.
                let (_, root) = this.with_container(Container::Field(key), |this| this.resolve_code(initializer, |this, root| this.transform_expr(root, mode)));
                // The resolved root (a smart cast may wrap it) replaces the raw one of a local field.
                if let DeclRef::Local(d) = r {
                    if let DeclKind::Field { initializer: init, .. } = &mut this.arena.decls[d.idx()].kind {
                        *init = Code { root, ..*init };
                    }
                }
                this.with_dfa(|d, h| d.exit_field(h, key));
            })
        });
    }

    /// The resolved super type a delegate field `d` of the containing class of the file stands
    /// for (`delegate_fields` maps it to the index of its super type ref).
    fn delegated_super_type_of_file_field(&self, d: ktrs_sema::hir::DeclId) -> Option<TypeId> {
        let Some(crate::body::context::Container::Class { symbol, decl, .. }) = self.context.container_if_any() else { return None };
        if decl.body.is_some() {
            return None;
        }
        let DeclKind::Class(k) = &self.file.decl(decl.decl).kind else { return None };
        let &(index, _) = k.delegate_fields.iter().find(|(_, f)| *f == d)?;
        let types = symbol.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len())?;
        types.get(index as usize).copied()
    }

    // ------------------------------------------------------------------ properties

    fn type_ref_kind(&self, r: DeclRef, t: ktrs_sema::hir::TypeRefId) -> &TypeRefKind {
        match r {
            DeclRef::File(_) => &self.file.type_ref(t).kind,
            DeclRef::Local(_) => &self.arena.type_ref(t).kind,
        }
    }

    /// `transformProperty` (members, top-level and local variables).
    pub fn transform_property(&mut self, r: DeclRef) {
        let DeclKind::Property(p) = self.decl(r).kind.clone() else { unreachable!() };
        let is_local_variable = p.is_local && !matches!(self.context.container_if_any(), Some(Container::Class { .. }));
        if is_local_variable && matches!(r, DeclRef::Local(_)) {
            return self.transform_local_variable(r);
        }
        let has_implicit_type = matches!(self.type_ref_kind(r, p.return_type), TypeRefKind::Implicit);
        let is_const = self.decl(r).modifiers.has(ktrs_sema::hir::Modifiers::CONST);
        // An explicit backing field without a type (`field = mutableListOf()`) has an implicit type
        // too (`cannotHaveDeepImplicitTypeRefs`).
        let field_has_implicit_type = p.backing_field.is_some_and(|bf| match &self.decl(self.same_arena(r, bf)).kind {
            DeclKind::BackingField { is_default: false, type_ref, .. } => matches!(self.type_ref_kind(r, *type_ref), TypeRefKind::Implicit),
            _ => false,
        });
        if !is_const && self.implicit_type_only && !has_implicit_type && !field_has_implicit_type {
            return;
        }
        let sym = self.callable_symbol_of(r);
        if let DeclRef::File(_) = r {
            let initializer_done = p.initializer.is_some_and(|c| self.phase.resolved(self.file.id, c.body).is_some());
            let delegate_done = p.delegate.is_some_and(|c| self.phase.resolved(self.file.id, c.body).is_some());
            // Another thread may have published the body before the property type (the type of a
            // delegated property comes from its getter, resolved after the delegate): skip only
            // once the type is known, else resolve again (first publication wins).
            if (initializer_done || delegate_done) && self.implicit_type_only && sym.data().return_type.get().is_some() {
                return;
            }
        }
        let computing = has_implicit_type && (matches!(r, DeclRef::File(_)) || self.is_local_class_member(r));
        let _guard = computing.then(|| super::implicit::ComputingGuard::enter(sym));
        let field = sym.data().accessors.get().and_then(|a| a.backing_field).filter(|_| field_has_implicit_type && matches!(r, DeclRef::File(_)));
        let _field_guard = field.map(super::implicit::ComputingGuard::enter);
        let tps: Vec<_> = sym.data().type_parameters.to_vec();
        let key = self.decl_ref_key(r);
        let cfa_mark = self.cfa_mark();
        self.with_dfa(|d, h| d.enter_property(h, key));
        self.with_type_parameters_of(&tps, |this| {
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::Property }, |this| {
                this.transform_declaration_annotations(r);
                // `forPropertyInitializer`
                if let Some(init) = p.initializer {
                    let expected = sym.data().return_type.get().copied().filter(|_| !has_implicit_type);
                    let mode = ResolutionMode::with_expected_type_or_independent(expected);
                    // An initializer published by the IMPLICIT_TYPES phase has no nodes in the
                    // graph of its class or file: see `cfa` "Implicit types".
                    let replay = this.cfa_initializer_needs_replay(r, init);
                    let (t, root) = this.for_property_initializer(|this| {
                        if replay {
                            this.cfa_replay(init, |this, root| this.transform_expr(root, mode))
                        } else {
                            this.resolve_code(init, |this, root| this.transform_expr(root, mode))
                        }
                    });
                    if let DeclRef::Local(d) = r {
                        if let DeclKind::Property(pd) = &mut this.arena.decls[d.idx()].kind {
                            pd.initializer = Some(Code { root, ..init });
                        }
                    }
                    if has_implicit_type && sym.data().return_type.get().is_none() {
                        let t = this.variable_type_from_initializer(sym, t, matches!(r, DeclRef::Local(_)));
                        let _ = sym.data().return_type.set(t);
                    }
                }
                // `canResolveBackingFieldEarly`: an explicit backing field is resolved in the
                // initializer scope (it sees the primary constructor parameters).
                let field = sym.data().accessors.get().and_then(|a| a.backing_field);
                let explicit_field = p.backing_field.filter(|bf| matches!(this.decl(this.same_arena(r, *bf)).kind, DeclKind::BackingField { is_default: false, .. }));
                if let Some(bf) = explicit_field {
                    let property_type = sym.data().return_type.get().copied();
                    this.for_property_initializer(|this| this.transform_backing_field(r, this.same_arena(r, bf), field, property_type));
                }
                let mut accessors_done = (false, false);
                if let Some(delegate) = p.delegate {
                    if matches!(r, DeclRef::File(_)) && this.phase.resolved(this.file.id, delegate.body).is_none() {
                        accessors_done = this.transform_file_delegated_property(r, sym, delegate, p.getter, p.setter, has_implicit_type);
                    } else if matches!(r, DeclRef::File(_)) {
                        this.cfa_opaque_delegate(r, delegate);
                    } else if matches!(r, DeclRef::Local(_)) {
                        let declared = sym.data().return_type.get().copied().filter(|_| !has_implicit_type);
                        this.transform_delegated_property_accessors(r, sym, delegate, p.getter, p.setter, declared, false);
                        accessors_done = (p.getter.is_some(), p.setter.is_some());
                    }
                }
                let property_type = sym.data().return_type.get().copied();
                // `transformBackingField` of the default backing field once the property type is
                // known (`canResolveBackingFieldEarly`): it gets the property type.
                if let (Some(t), Some(bf), None) = (property_type, field, explicit_field) {
                    let _ = bf.data().return_type.set(t);
                }
                // `resolveAccessors`. For an implicit type (`shouldResolveEverything` false), a
                // custom setter body is not resolved, nor a getter body once the type is known
                // (they may refer back to declarations whose types are being computed).
                let is_default = |a: Option<DeclId>| a.is_none_or(|a| matches!(&this.decl(this.same_arena(r, a)).kind, DeclKind::PropertyAccessor(acc) if acc.is_default));
                let may_resolve_setter = !this.implicit_type_only || is_default(p.getter) && is_default(p.setter);
                let may_resolve_getter = may_resolve_setter || property_type.is_none();
                if let Some(g) = p.getter.filter(|_| !accessors_done.0 && may_resolve_getter) {
                    this.transform_accessor(r, sym, this.same_arena(r, g), property_type);
                }
                if has_implicit_type && sym.data().return_type.get().is_none() {
                    // `storeVariableReturnType`: from the getter's expression body.
                    let t = p.getter.and_then(|g| this.accessor_symbol(this.same_arena(r, g))).and_then(|g| g.data().return_type.get().copied());
                    let t = t.unwrap_or_else(|| {
                        let d = ConeDiagnostic::LocalVariableNoTypeOrInitializer(sym);
                        this.error_type(&d)
                    });
                    let _ = sym.data().return_type.set(t);
                }
                let property_type = sym.data().return_type.get().copied();
                if let (Some(t), DeclRef::File(_)) = (property_type, r) {
                    this.store_property_type_in_accessors(r, p.getter, p.setter, t);
                }
                if let Some(s) = p.setter.filter(|_| !accessors_done.1 && may_resolve_setter) {
                    this.transform_accessor(r, sym, this.same_arena(r, s), property_type);
                }
                if let Some(bf) = p.backing_field.filter(|_| explicit_field.is_none()) {
                    this.transform_backing_field(r, this.same_arena(r, bf), field, property_type);
                }
            })
        });
        self.with_dfa(|d, h| {
            let g = d.exit_property(h, key);
            h.record_unreachable_code(&d.graph_builder.cfg, Some(key), g);
            h.cfa_property_completed(&d.graph_builder.cfg, key, g, cfa_mark);
        });
    }

    /// The type of a variable from its resolved initializer (`storeVariableReturnType` +
    /// `approximateDeclarationType`).
    fn variable_type_from_initializer(&self, sym: CallableSymbol, t: Option<TypeId>, is_local: bool) -> TypeId {
        match t {
            Some(t) => super::implicit::approximate_declaration_type(self, sym, t, is_local),
            None => TypeId::error(ErrorKind::Other("No result type for initializer".into())),
        }
    }

    /// The getter's and setter parameter's types of a property whose type became known.
    fn store_property_type_in_accessors(&mut self, r: DeclRef, getter: Option<DeclId>, setter: Option<DeclId>, t: TypeId) {
        if let Some(g) = getter.and_then(|g| self.accessor_symbol(self.same_arena(r, g))) {
            let _ = g.data().return_type.set(t);
        }
        if let Some(s) = setter {
            let sr = self.same_arena(r, s);
            if let Some(ss) = self.accessor_symbol(sr) {
                let _ = ss.data().return_type.set(self.builtin_types().unit);
            }
            if let DeclKind::PropertyAccessor(a) = self.decl(sr).kind.clone() {
                for vp in a.value_parameters {
                    if let Some(ps) = self.value_parameter_symbol(self.same_arena(r, vp)) {
                        let _ = ps.data().return_type.set(t);
                    }
                }
            }
        }
    }

    fn accessor_symbol(&self, r: DeclRef) -> Option<CallableSymbol> {
        match self.decl_ref_symbol(r) {
            Some(LocalSymbol::Callable(c)) => Some(c),
            _ => None,
        }
    }

    /// `withProperty` + `withPropertyAccessor(property, accessor)` of
    /// `FirDeclarationsContractResolveTransformer.transformPropertyAccessor` for an accessor of a
    /// property of the file arena: `f` runs where the accessor's contract is resolved (the
    /// property's label and receiver, context parameters and the setter's parameter in scope).
    pub(crate) fn with_property_accessor_for_contract<R>(&mut self, property: DeclId, accessor: DeclId, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let (pr, ar) = (DeclRef::File(property), DeclRef::File(accessor));
        let DeclKind::Property(p) = self.decl(pr).kind.clone() else { return None };
        let DeclKind::PropertyAccessor(a) = self.decl(ar).kind.clone() else { return None };
        let property_sym = self.callable_symbol_of(pr);
        let sym = self.accessor_symbol(ar)?;
        let receiver = self.signature_of(property_sym).and_then(|s| s.receiver);
        let label = self.decl(pr).name;
        let tps: Vec<_> = property_sym.data().type_parameters.to_vec();
        let (property_key, key) = (self.decl_ref_key(pr), self.decl_ref_key(ar));
        let property_type = property_sym.data().return_type.get().copied();
        Some(self.with_type_parameters_of(&tps, |this| {
            this.with_container(Container::Callable { symbol: property_sym, decl: property_key, kind: CallableContainerKind::Property }, |this| {
                this.with_tower_data_cleanup(|this| {
                    this.context.add_local_scope(FirLocalScope::new());
                    for cp in &p.context_parameters {
                        if let Some(s) = this.value_parameter_symbol(DeclRef::File(*cp)) {
                            let n = this.decl(DeclRef::File(*cp)).name;
                            this.context.store_variable(n, s);
                        }
                    }
                    this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::PropertyAccessor }, |this| {
                        let params = this.parameters_of(ar, &a.value_parameters);
                        let context_values: Vec<(CallableSymbol, TypeId, bool)> = this
                            .parameters_of(pr, &p.context_parameters)
                            .iter()
                            .map(|(cr, _, s)| {
                                let legacy = matches!(&this.decl(*cr).kind, DeclKind::ValueParameter(v) if v.kind == ValueParameterKind::LegacyContextReceiver);
                                (*s, this.return_type_of(*s), legacy)
                            })
                            .collect();
                        this.with_label_and_receiver_type(Some(label), property_sym, receiver, &context_values, |this| {
                            this.with_tower_data_cleanup(|this| {
                                this.context.add_local_scope(FirLocalScope::new());
                                for (_, n, s) in &params {
                                    if let Some(t) = property_type {
                                        let _ = s.data().return_type.set(t);
                                    }
                                    this.context.store_variable(*n, *s);
                                }
                                f(this)
                            })
                        })
                    })
                })
            })
        }))
    }

    /// `transformAccessor` (`withPropertyAccessor`).
    fn transform_accessor(&mut self, property: DeclRef, property_sym: CallableSymbol, accessor: DeclRef, property_type: Option<TypeId>) {
        let DeclKind::PropertyAccessor(a) = self.decl(accessor).kind.clone() else { unreachable!() };
        let Some(sym) = self.accessor_symbol(accessor) else { return };
        let DeclKind::Property(p) = self.decl(property).kind.clone() else { unreachable!() };
        let key = self.decl_ref_key(accessor);
        let cfa_mark = self.cfa_mark();
        let receiver = self.signature_of(property_sym).and_then(|s| s.receiver);
        let label = self.decl(property).name;
        let has_body = a.body.is_some() && !a.is_default;
        self.with_tower_data_cleanup(|this| {
            if has_body || !a.is_getter {
                this.context.add_local_scope(FirLocalScope::new());
            }
            if has_body {
                for cp in &p.context_parameters {
                    let cr = this.same_arena(property, *cp);
                    if let Some(s) = this.value_parameter_symbol(cr) {
                        let n = this.decl(cr).name;
                        this.context.store_variable(n, s);
                    }
                }
                // `returnTypeRef !is FirImplicitTypeRef`: declared, or already inferred from the
                // initializer (implicit types are resolved before the accessors).
                let has_return_type = property_sym.data().return_type.get().is_some();
                if receiver.is_none() && has_return_type && p.delegate.is_none() && p.context_parameters.is_empty() {
                    if let Some(bf) = property_sym.data().accessors.get().and_then(|acc| acc.backing_field) {
                        this.context.store_backing_field(bf);
                    }
                }
            }
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::PropertyAccessor }, |this| {
                // The annotations of an accessor without a body too (`@get:A(x) val p = 0`: the
                // raw builder moves them to the default accessor), and of the setter's parameter
                // (`set(@A(x) value)`, `@setparam:A(x)`), as for the parameters of a function.
                if !this.implicit_type_only {
                    this.transform_declaration_annotations(accessor);
                    if matches!(accessor, DeclRef::File(_)) {
                        for &vp in &a.value_parameters {
                            let pr = this.same_arena(accessor, vp);
                            this.transform_declaration_annotations(pr);
                        }
                    }
                }
                if !has_body {
                    return;
                }
                let params = this.parameters_of(accessor, &a.value_parameters);
                // `withLabelAndReceiverType(property.name, property, ...)`: the property's context
                // parameters are implicit values of its accessors.
                let context_values: Vec<(CallableSymbol, TypeId, bool)> = this
                    .parameters_of(property, &p.context_parameters)
                    .iter()
                    .map(|(pr, _, s)| {
                        let legacy = matches!(&this.decl(*pr).kind, DeclKind::ValueParameter(v) if v.kind == ValueParameterKind::LegacyContextReceiver);
                        (*s, this.return_type_of(*s), legacy)
                    })
                    .collect();
                this.with_dfa(|d, h| d.enter_function(h, key));
                this.with_label_and_receiver_type(Some(label), property_sym, receiver, &context_values, |this| {
                    this.with_tower_data_cleanup(|this| {
                        this.context.add_local_scope(FirLocalScope::new());
                        for (_, n, s) in &params {
                            if let Some(t) = property_type {
                                let _ = s.data().return_type.set(t);
                            }
                            this.context.store_variable(*n, *s);
                        }
                        let body = a.body.expect("accessor body");
                        let (_, root) = this.with_full_resolution(|this| this.resolve_code(body, |this, root| this.transform_expr(root, ResolutionMode::ContextIndependent)));
                        if let DeclRef::Local(d) = accessor {
                            if let DeclKind::PropertyAccessor(ad) = &mut this.arena.decls[d.idx()].kind {
                                ad.body = Some(Code { root, ..body });
                            }
                        }
                        if a.is_getter && sym.data().return_type.get().is_none() && !this.defer_getter_return_type {
                            let t = this.implicit_return_type_from_accessor_body(accessor, sym, body);
                            let _ = sym.data().return_type.set(t);
                        }
                    })
                });
                this.with_dfa(|d, h| {
            let g = d.exit_function(h, key);
            h.record_unreachable_code(&d.graph_builder.cfg, Some(key), g);
            h.cfa_function_completed(&d.graph_builder.cfg, key, g, cfa_mark);
        });
            })
        });
    }

    fn implicit_return_type_from_accessor_body(&self, accessor: DeclRef, sym: CallableSymbol, body: Code) -> TypeId {
        // Only an expression body gives the type: `get() { return 1 }` has the same shape as the
        // desugared `get() = 1`.
        let expression_body = matches!(&self.decl(accessor).kind, DeclKind::PropertyAccessor(a) if a.has_expression_body);
        match self.accessor_body_result_type(accessor, body).filter(|_| expression_body) {
            Some(t) => super::implicit::approximate_declaration_type(self, sym, t, false),
            None => TypeId::error(ErrorKind::Other("getter without expression body".into())),
        }
    }

    /// The type of the returned expression of an expression-bodied accessor.
    fn accessor_body_result_type(&self, accessor: DeclRef, body: Code) -> Option<TypeId> {
        let read = |arena: &ktrs_sema::hir::Body, root: ExprId| -> Option<TypeId> {
            let ExprKind::Block { statements } = &arena.expr(root).kind else { return None };
            let [Stmt::Expr(e)] = statements.as_slice() else { return None };
            let ExprKind::Return { result, .. } = &arena.expr(*e).kind else { return None };
            arena.expr(*result).ty
        };
        let t = match accessor {
            DeclRef::Local(_) => {
                let root = match &self.decl(accessor).kind {
                    DeclKind::PropertyAccessor(a) => a.body.map(|b| b.root).unwrap_or(body.root),
                    _ => body.root,
                };
                read(&self.arena, root)
            }
            DeclRef::File(_) => {
                let staged = self.deferred_publication.as_ref().and_then(|bs| bs.iter().find(|b| b.body == body.body));
                staged.map(|b| (&b.arena, b.root))
                    .or_else(|| self.phase.resolved(self.file.id, body.body).map(|b| (&b.arena, b.root)))
                    .and_then(|(arena, root)| read(arena, root))
            }
        };
        t
    }

    /// `transformBackingField` with an explicit initializer (`field = ...`).
    /// The initializer is resolved against the field's own type when it has one, else against
    /// the property type; an explicit field without a type gets the initializer's type.
    fn transform_backing_field(&mut self, property: DeclRef, r: DeclRef, field: Option<CallableSymbol>, property_type: Option<TypeId>) {
        let DeclKind::BackingField { initializer, is_default, .. } = self.decl(r).kind.clone() else { return };
        // `@field:A(x)` and `@delegate:A(x)` (the raw builder moves them to the field).
        if !self.implicit_type_only {
            self.transform_declaration_annotations(r);
        }
        let field_type = field.and_then(|f| f.data().return_type.get().copied());
        let initializer_type = initializer.map(|init| {
            let mode = ResolutionMode::with_expected_type_or_independent(field_type.or(property_type));
            // Published by the IMPLICIT_TYPES phase when the field type is implicit (as property
            // initializers): replayed for the graph of the file or class.
            if self.cfa_initializer_needs_replay(property, init) {
                self.cfa_replay(init, |this, root| this.transform_expr(root, mode)).0
            } else {
                self.resolve_code(init, |this, root| this.transform_expr(root, mode)).0
            }
        });
        let Some(field) = field.filter(|_| !is_default && field_type.is_none()) else { return };
        let t = match initializer_type.flatten() {
            Some(t) => super::implicit::approximate_declaration_type(self, field, t, false),
            None => TypeId::error(ErrorKind::Other("Cannot infer variable type without an initializer".into())),
        };
        let _ = field.data().return_type.set(t);
    }

    /// `getResolvedProvideDelegateIfSuccessful` inside a delegate inference session: the call is
    /// resolved without completion and selected when its candidate is successful.
    fn provide_delegate_in_session_if_successful(&mut self, provide_delegate_call: ExprId, delegate: ExprId) -> Option<ExprId> {
        let diagnostics = self.diagnostics.len();
        self.set_explicit_receiver(provide_delegate_call, Some(delegate));
        let call = self.transform_function_call_internal(provide_delegate_call, ResolutionMode::RECEIVER_RESOLUTION, super::expressions::CallResolutionMode::ProvideDelegate);
        let successful = self.calls.candidate_of.get(&self.xref(call)).is_some_and(|c| {
            !matches!(c.symbol(), crate::calls::candidate::CandidateSymbol::ErrorFunction | crate::calls::candidate::CandidateSymbol::ErrorProperty) && c.is_successful()
        });
        if successful {
            let candidate = self.calls.candidate_of[&self.xref(call)].clone();
            let ty = crate::calls::completion::initial_type_of_candidate(self, &candidate);
            let Some(crate::calls::completion::InferenceSession::Delegate(session)) = &self.inference_session else { unreachable!("delegate session") };
            let ty = session.provide_delegate_result_type(&candidate, ty);
            self.set_ty(call, ty);
            return Some(call);
        }
        self.diagnostics.truncate(diagnostics);
        None
    }

    /// File properties own several arenas; keep all of them private until the delegate
    /// session has completed and written its results. Local variables use the same session
    /// machinery in their enclosing arena.
    fn transform_file_delegated_property(&mut self, r: DeclRef, sym: CallableSymbol, delegate: Code, getter: Option<DeclId>, setter: Option<DeclId>, has_implicit_type: bool) -> (bool, bool) {
        let declared = sym.data().return_type.get().copied().filter(|_| !has_implicit_type);
        let (root, resolved) = self.with_private_body(delegate, |this, _| {
            this.transform_delegated_property_accessors(r, sym, delegate, getter, setter, declared, false)
        });
        self.phase.publish(self.file.id, super::ResolvedBody { root, ..resolved });
        (getter.is_some(), setter.is_some())
    }

    /// `transformPropertyAccessorsWithDelegate`: resolve the delegate in dependent mode,
    /// then provideDelegate/getValue (and setValue only for explicitly typed properties)
    /// in one inference session. Publish property/accessor types only after completion.
    fn transform_delegated_property_accessors(&mut self, r: DeclRef, sym: CallableSymbol, delegate: Code, getter: Option<DeclId>, setter: Option<DeclId>, declared: Option<TypeId>, is_local_variable: bool) -> ExprId {
        use crate::calls::completion::delegate::{DelegateCompletion, DelegateSession};
        use crate::calls::completion::InferenceSession;
        let is_file = matches!(r, DeclRef::File(_));
        self.dfa.enter_delegate_expression();
        let root = delegate.root;
        let (expression, provide_delegate_call) = match self.kind(root).clone() {
            ExprKind::WrappedDelegate { expression, provide_delegate_call } => (expression, Some(provide_delegate_call)),
            _ => (root, None),
        };
        let e = if !is_local_variable {
            self.for_property_initializer(|this| this.transform_expr(expression, ResolutionMode::Delegate))
        } else {
            self.transform_expr(expression, ResolutionMode::Delegate)
        };
        self.approximate_integer_literal_and_operator(e, None);
        let session = DelegateSession::new(self, Some(self.xref(e)));
        let outer = self.inference_session.replace(InferenceSession::Delegate(session.clone()));
        let e = match provide_delegate_call {
            Some(call) => self.provide_delegate_in_session_if_successful(call, e).unwrap_or(e),
            None => e,
        };
        let root = if provide_delegate_call.is_some() {
            if let ExprKind::WrappedDelegate { expression, .. } = &mut self.e_mut(root).kind {
                *expression = e;
            }
            root
        } else { e };
        if let Some(t) = self.ty(e) { self.set_ty(root, t); }
        if let DeclRef::Local(d) = r {
            if let DeclKind::Property(pd) = &mut self.arena.decls[d.idx()].kind {
                pd.delegate = Some(Code { root, ..delegate });
            }
        }
        if let (Some(t), Some(gs)) = (declared, getter.and_then(|g| self.accessor_symbol(self.same_arena(r, g)))) {
            let _ = gs.data().return_type.set(t);
        }
        let previous_bodies = if is_file { self.deferred_publication.replace(Vec::new()) } else { None };
        let deferred = std::mem::replace(&mut self.defer_getter_return_type, true);
        if let Some(g) = getter {
            self.transform_accessor(r, sym, self.same_arena(r, g), declared);
        }
        if declared.is_some() {
            if let Some(s) = setter {
                self.transform_accessor(r, sym, self.same_arena(r, s), declared);
            }
        }
        self.defer_getter_return_type = deferred;
        self.inference_session = outer;
        let current_type = declared.or_else(|| getter.and_then(|g| {
            let g = self.same_arena(r, g);
            let DeclKind::PropertyAccessor(a) = &self.decl(g).kind else { return None };
            self.accessor_body_result_type(g, a.body?)
        }));
        let completion = session.complete_session_or_postpone_if_non_root(self);
        let completed = matches!(&completion, DelegateCompletion::Completed { .. });
        let current_type = match completion {
            DelegateCompletion::Completed { writes, substitutor } => {
                for w in writes { self.apply_completion_write(w); }
                // Delegate-field accesses are leaves, so the call results writer does not
                // visit their types. They must carry the completed delegate type too.
                let ctx = self.ctx;
                let substitute_fields = |arena: &mut ktrs_sema::hir::Body| {
                    for expr in &mut arena.exprs {
                        if matches!(&expr.kind, ExprKind::QualifiedAccess { callee: ktrs_sema::hir::Reference::DelegateField { property, .. }, .. } if *property == r) {
                            expr.ty = expr.ty.map(|t| substitutor.0.substitute_or_self(ctx, t));
                        }
                    }
                };
                substitute_fields(&mut self.arena);
                if let Some(bodies) = &mut self.deferred_publication {
                    for body in bodies { substitute_fields(&mut body.arena); }
                }
                current_type.map(|t| substitutor.0.substitute_or_self(self.ctx, t))
            }
            DelegateCompletion::Postponed => current_type,
        };
        let e = match self.kind(root) {
            ExprKind::WrappedDelegate { expression, .. } => *expression,
            _ => root,
        };
        if let Some(t) = self.ty(e) { self.set_ty(root, t); }
        if declared.is_none() {
            let t = current_type.map(|t| super::implicit::approximate_declaration_type(self, sym, t, !is_file))
                .unwrap_or_else(|| TypeId::error(ErrorKind::Other("delegated property without getter type".into())));
            let _ = sym.data().return_type.set(t);
        }
        let t = sym.data().return_type.get().copied();
        if let Some(t) = t { self.store_property_type_in_accessors(r, getter, setter, t); }
        if declared.is_none() {
            if let Some(s) = setter {
                self.transform_accessor(r, sym, self.same_arena(r, s), t);
            }
        }
        if completed { self.analyze_remaining_lambda_arguments(e); }
        let dr = self.xref(root);
        self.with_dfa(|dfa, h| dfa.exit_delegate_expression(h, dr));
        if is_file {
            let bodies = std::mem::replace(&mut self.deferred_publication, previous_bodies).expect("deferring accessors");
            for body in bodies { self.phase.publish(self.file.id, body); }
        }
        root
    }

    fn transform_local_variable(&mut self, r: DeclRef) {
        let DeclRef::Local(d) = r else { unreachable!() };
        let DeclKind::Property(p) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        let name = self.arena.decls[d.idx()].name;
        let sym = self.create_local_variable_symbol(d, name, CallableKind::LocalVariable);
        let key = self.dkey(d);
        self.with_dfa(|dfa, h| dfa.enter_local_variable_declaration(h, key));
        let declared = self.resolve_type_ref_in_body(p.return_type);
        if let Some(t) = declared {
            let _ = sym.data().return_type.set(t);
        }
        self.transform_declaration_annotations(r);
        if let Some(delegate) = p.delegate {
            // `transformPropertyAccessorsWithDelegate`: the type of an implicitly typed delegated
            // variable is the type of its getter (`getValue`).
            self.create_local_variable_accessor_symbols(d, sym);
            self.transform_delegated_property_accessors(r, sym, delegate, p.getter, p.setter, declared, true);
        } else if let Some(init) = p.initializer {
            let mode = ResolutionMode::with_expected_type_or_independent(declared);
            let root = self.transform_expr(init.root, mode);
            if let DeclKind::Property(pd) = &mut self.arena.decls[d.idx()].kind {
                pd.initializer = Some(Code { root, ..init });
            }
            if declared.is_none() {
                let t = self.ty(self.unwrap_smartcast_expression(root));
                let t = self.variable_type_from_initializer(sym, t, true);
                let _ = sym.data().return_type.set(t);
            }
        } else if declared.is_none() {
            // `buildErrorTypeRef { diagnostic = ConeLocalVariableNoTypeOrInitializer; source = variable.source }`
            let diagnostic = ConeDiagnostic::LocalVariableNoTypeOrInitializer(sym);
            let t = self.error_type(&diagnostic);
            let _ = sym.data().return_type.set(t);
            let id = self.cone(diagnostic);
            self.arena.type_refs[p.return_type.idx()].source = self.arena.decls[d.idx()].source;
            self.body_type_ref_errors.push((p.return_type, id));
        }
        if let Some(t) = sym.data().return_type.get().copied() {
            self.arena.type_refs[p.return_type.idx()].ty = Some(t);
        }
        self.context.store_variable(name, sym);
        let initializer = match &self.arena.decls[d.idx()].kind {
            DeclKind::Property(pd) => pd.initializer.or(pd.delegate).map(|c| self.xref(c.root)),
            _ => None,
        };
        let had_explicit_type = declared.is_some();
        self.with_dfa(|dfa, h| dfa.exit_local_variable_declaration(h, key, sym, initializer, had_explicit_type));
        self.cfa_declare_local(sym);
        // `requiresInitialization(isForInitialization = false)`
        if p.initializer.is_none() && p.delegate.is_none() && !p.is_catch_parameter {
            self.cfa_declare_uninitialized_local(sym);
        }
    }

    // ------------------------------------------------------------------ anonymous functions

    /// `transformAnonymousFunctionExpression`.
    pub fn transform_anonymous_function_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::AnonymousFunction(d) = self.kind(id).clone() else { unreachable!() };
        let f = match &self.arena.decls[d.idx()].kind {
            DeclKind::AnonymousFunction(f) => f.clone(),
            _ => unreachable!(),
        };
        if f.resolved.is_some() {
            return id;
        }
        let name = self.arena.decls[d.idx()].name;
        let sym = self.create_local_variable_symbol(d, name, CallableKind::AnonymousFunction);
        let tps = self.create_local_type_parameters(&f.type_parameters);
        // `context.withTypeParametersOf(anonymousFunction)`: `fun <T> (t: T) {}` (reported by
        // TYPE_PARAMETERS_NOT_ALLOWED) resolves `T`.
        self.with_type_parameters_of(&tps, |this| {
            this.resolve_local_type_parameter_bounds(&f.type_parameters);
            // `anonymousFunction.transformAnnotations` (e.g. `list.map @Suppress("x") { .. }`),
            // in the IMPLICIT_TYPES phase too.
            this.transform_local_declaration_annotations(d);
            let _ = this.resolve_type_ref_in_body(f.return_type);
            if let Some(r) = &f.receiver {
                let _ = this.resolve_type_ref_in_body(r.type_ref);
            }
            for p in f.context_parameters.iter().chain(&f.value_parameters) {
                if let DeclKind::ValueParameter(vp) = &this.arena.decls[p.idx()].kind {
                    let tr = vp.type_ref;
                    let _ = this.resolve_type_ref_in_body(tr);
                }
                let pname = this.arena.decls[p.idx()].name;
                this.create_local_variable_symbol(*p, pname, CallableKind::ValueParameter);
            }
            let _ = sym;
            match mode {
                ResolutionMode::ContextDependent { .. } => {
                    let key = crate::dfa::host::DeclKey { body: this.body_id, decl: d };
                    let er = this.xref(id);
                    this.with_dfa(|dfa, h| dfa.enter_anonymous_function_expression(h, er, key));
                    this.pending_lambdas.insert((this.body_id, d));
                    let snapshot = this.context.tower_data_context().create_snapshot(true);
                    this.context.anonymous_function_contexts.insert(key, snapshot);
                    id
                }
                ResolutionMode::WithExpected(w) => this.transform_top_level_anonymous_function(id, Some(w.expected_type)),
                _ => this.transform_top_level_anonymous_function(id, None),
            }
        })
    }

    /// `transformTopLevelAnonymousFunctionExpression`: lambdas that are not call arguments.
    fn transform_top_level_anonymous_function(&mut self, id: ExprId, expected: Option<TypeId>) -> ExprId {
        if self.supports(ktrs_sema::typesystem::LanguageFeature::ResolveTopLevelLambdasAsSyntheticCallArgument) {
            return self.resolve_anonymous_function_expression_with_synthetic_outer_call(id, expected);
        }
        self.transform_top_level_anonymous_function_expression(id, expected)
    }

    /// `transformTopLevelAnonymousFunctionInObsoleteWay`: a lambda that is not a call argument,
    /// with its parameter, receiver and return types taken from the expected function type.
    pub fn transform_top_level_anonymous_function_expression(&mut self, id: ExprId, expected: Option<TypeId>) -> ExprId {
        let ExprKind::AnonymousFunction(d) = self.kind(id).clone() else { unreachable!() };
        let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        let er = self.xref(id);
        let dk = self.dkey(d);
        self.with_dfa(|dfa, h| dfa.enter_anonymous_function_expression(h, er, dk));
        let info = expected.and_then(|t| super::implicit::extract_lambda_info_from_function_type(self, t, &f));
        // `receiverParameter?.takeIf { it.typeRef !is FirImplicitTypeRef } ?: atom.receiverType`
        // (not when the first parameter is coerced to the receiver).
        let declared_receiver = f.receiver.as_ref().and_then(|r| self.arena.type_ref(r.type_ref).ty);
        let receiver = declared_receiver.or_else(|| info.as_ref().filter(|i| !i.coerce_first_parameter_to_extension_receiver).and_then(|i| i.receiver));
        let mut params: Vec<TypeId> = Vec::new();
        let mut value_parameters = f.value_parameters.clone();
        // `obtainValueParametersFromResolvedLambdaAtom`: `it`, or the atom's parameter types
        // (with the coerced receiver first).
        let mut expected_parameters: Vec<TypeId> = Vec::new();
        if let Some(i) = &info {
            if f.value_parameters.is_empty() && i.parameters.len() == 1 {
                let it = self.create_it_parameter(d, i.parameters[0]);
                value_parameters.push(it);
            }
            if i.coerce_first_parameter_to_extension_receiver {
                expected_parameters.push(i.receiver.expect("coercion to an extension function type, but no receiver found"));
            }
            expected_parameters.extend(i.parameters.iter().copied());
        }
        for (i, p) in value_parameters.iter().enumerate() {
            let declared = match &self.arena.decls[p.idx()].kind {
                DeclKind::ValueParameter(vp) => self.arena.type_ref(vp.type_ref).ty,
                _ => None,
            };
            let t = declared
                .or_else(|| expected_parameters.get(i).copied())
                // `ConeCannotInferValueParameterType.readableDescriptionAsTypeConstructor`.
                .unwrap_or_else(|| TypeId::error(ErrorKind::Other(format!("Unknown type for value parameter {}", self.arena.decls[p.idx()].name.as_str()).into())));
            if let Some(LocalSymbol::Callable(s)) = self.local_symbol(*p) {
                let _ = s.data().return_type.set(t);
            }
            params.push(t);
        }
        if let DeclKind::AnonymousFunction(af) = &mut self.arena.decls[d.idx()].kind {
            af.value_parameters = value_parameters.clone();
        }
        let declared_return = self.arena.type_ref(f.return_type).ty;
        let expected_return = declared_return.or_else(|| info.as_ref().map(|i| i.return_type));
        let return_type = self.transform_anonymous_function_body(id, d, receiver, expected_return);
        let return_type = declared_return.unwrap_or(return_type);
        // The raw builder represents `suspend { ... }` as a lambda with SUSPEND.
        // Preserve its own function kind even without a contextual expected type.
        let kind = if self.arena.decls[d.idx()].modifiers.has(ktrs_sema::hir::Modifiers::SUSPEND) {
            FunctionTypeKind::SuspendFunction
        } else {
            info.as_ref().map(|i| i.kind).unwrap_or(FunctionTypeKind::Function)
        };
        let fn_type = construct_function_type(kind, receiver, &params, return_type);
        if let Some(LocalSymbol::Callable(s)) = self.local_symbol(d) {
            let _ = s.data().return_type.set(return_type);
            let _ = s.data().signature.set(Signature {
                receiver,
                context_parameters: Default::default(),
                value_parameters: value_parameters
                    .iter()
                    .zip(&params)
                    .map(|(p, t)| ValueParam {
                        name: self.arena.decls[p.idx()].name,
                        ty: *t,
                        vararg_element: None,
                        has_default: false,
                        is_crossinline: false,
                        is_noinline: false,
                        symbol: match self.local_symbol(*p) {
                            Some(LocalSymbol::Callable(c)) => Some(c),
                            _ => None,
                        },
                    })
                    .collect(),
            });
        }
        if let DeclKind::AnonymousFunction(af) = &mut self.arena.decls[d.idx()].kind {
            af.value_parameters = value_parameters;
            af.resolved = Some(Box::new(ResolvedAnonymousFunction {
                invocation_kind: None,
                lambda_argument_parent: None,
                inline_status: InlineStatus::Unknown,
                function_type: fn_type,
                implicit_it: None,
            }));
        }
        self.set_ty(id, fn_type);
        id
    }

    /// The implicit `it` parameter of a lambda with one parameter.
    pub fn create_it_parameter(&mut self, lambda: DeclId, t: TypeId) -> DeclId {
        let source = self.arena.decls[lambda.idx()].source;
        let type_ref = self.alloc_type_ref(ktrs_sema::hir::TypeRef { source: ktrs_sema::hir::Source::NONE, kind: TypeRefKind::Resolved(t), annotations: Default::default(), ty: Some(t) });
        let decl = ktrs_sema::hir::Decl {
            source,
            name: Name::identifier("it"),
            origin: ktrs_sema::hir::DeclOrigin::Source,
            modifiers: Default::default(),
            annotations: Vec::new().into(),
            kind: DeclKind::ValueParameter(ktrs_sema::hir::ValueParameterDecl {
                type_ref,
                default_value: None,
                is_vararg: false,
                is_crossinline: false,
                is_noinline: false,
                kind: ValueParameterKind::Regular,
                val_or_var: None,
            }),
        };
        let it = self.alloc_decl(decl);
        let s = self.create_local_variable_symbol(it, Name::identifier("it"), CallableKind::ValueParameter);
        let _ = s.data().return_type.set(t);
        it
    }

    /// A context parameter a lambda takes from its expected function type
    /// (`LambdaAnalyzerImpl`: `buildValueParameter` named `_`, `FirValueParameterKind.ContextParameter`).
    pub fn create_lambda_context_parameter(&mut self, lambda: DeclId, t: TypeId) -> CallableSymbol {
        let source = self.arena.decls[lambda.idx()].source;
        let type_ref = self.alloc_type_ref(ktrs_sema::hir::TypeRef { source: ktrs_sema::hir::Source::NONE, kind: TypeRefKind::Resolved(t), annotations: Default::default(), ty: Some(t) });
        let decl = ktrs_sema::hir::Decl {
            source,
            name: Name::new("_"),
            origin: ktrs_sema::hir::DeclOrigin::Source,
            modifiers: Default::default(),
            annotations: Vec::new().into(),
            kind: DeclKind::ValueParameter(ktrs_sema::hir::ValueParameterDecl {
                type_ref,
                default_value: None,
                is_vararg: false,
                is_crossinline: false,
                is_noinline: false,
                kind: ValueParameterKind::ContextParameter,
                val_or_var: None,
            }),
        };
        let p = self.alloc_decl(decl);
        let s = self.create_local_variable_symbol(p, Name::new("_"), CallableKind::ValueParameter);
        let _ = s.data().return_type.set(t);
        s
    }

    /// `transformAnonymousFunctionBody`: resolve the body without computing a common
    /// return type. Call arguments may still return unfixed inference variables; their
    /// return expressions are constrained by lambda completion instead.
    pub fn resolve_anonymous_function_body(&mut self, expr: ExprId, d: DeclId, receiver: Option<TypeId>, expected_return: Option<TypeId>) {
        let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { unreachable!() };
        let sym = match self.local_symbol(d) {
            Some(LocalSymbol::Callable(c)) => c,
            _ => self.create_local_variable_symbol(d, Name::new("<anonymous>"), CallableKind::AnonymousFunction),
        };
        // K2's transformAnonymousFunctionBody updates the implicit return type before
        // resolving the body, so explicit return@label expressions see the same expected
        // type as the last expression. Keep this in the mutable arena until completion:
        // PCLA can still supply an unfixed type variable here.
        if let Some(t) = expected_return {
            if matches!(self.arena.type_ref(f.return_type).kind, TypeRefKind::Implicit) {
                self.arena.type_refs[f.return_type.idx()].ty = Some(t);
            }
        }
        let label = f.label.map(|l| l.name);
        let key = crate::dfa::host::DeclKey { body: self.body_id, decl: d };
        self.analyzed_lambdas.insert((self.body_id, d));
        self.pending_lambdas.remove(&(self.body_id, d));
        let _ = expr;
        self.with_full_resolution(|this| this.with_tower_data_cleanup(|this| {
            this.context.add_local_scope(FirLocalScope::new());
            this.with_container(Container::Callable { symbol: sym, decl: key, kind: CallableContainerKind::AnonymousFunction }, |this| {
                let cfa_mark = this.cfa_mark();
                let cfa_repeatable = this.cfa_enter_anonymous_function(key);
                this.with_dfa(|dfa, h| dfa.enter_function(h, key));
                // The declared context parameters of an anonymous function, else those the
                // lambda took from its expected type.
                let context_values: Vec<(CallableSymbol, TypeId, bool)> = if f.context_parameters.is_empty() {
                    this.lambda_context_parameters.get(&(this.body_id, d)).map(|v| v.iter().map(|(s, t)| (*s, *t, false)).collect()).unwrap_or_default()
                } else {
                    f.context_parameters
                        .iter()
                        .filter_map(|p| match this.local_symbol(*p) {
                            Some(LocalSymbol::Callable(s)) => Some((s, this.return_type_of(s), false)),
                            _ => None,
                        })
                        .collect()
                };
                this.with_label_and_receiver_type(label, sym, receiver, &context_values, |this| {
                    let params = match &this.arena.decls[d.idx()].kind {
                        DeclKind::AnonymousFunction(af) => af.context_parameters.iter().chain(&af.value_parameters).copied().collect::<Vec<_>>(),
                        _ => unreachable!(),
                    };
                    for p in params {
                        let n = this.arena.decls[p.idx()].name;
                        if let Some(LocalSymbol::Callable(s)) = this.local_symbol(p) {
                            this.context.store_variable(n, s);
                        }
                    }
                    if let Some(body) = f.body {
                        let mode = match expected_return {
                            Some(t) => ResolutionMode::with_expected_type(t),
                            None => ResolutionMode::CONTEXT_DEPENDENT,
                        };
                        let root = this.transform_expr(body.root, mode);
                        if let DeclKind::AnonymousFunction(af) = &mut this.arena.decls[d.idx()].kind {
                            af.body = Some(Code { root, ..body });
                        }
                    }
                });
                this.with_dfa(|dfa, h| {
            let g = dfa.exit_function(h, key);
            h.record_unreachable_code(&dfa.graph_builder.cfg, Some(key), g);
            h.cfa_function_completed(&dfa.graph_builder.cfg, key, g, cfa_mark);
        });
                if cfa_repeatable {
                    this.cfa_exit_repeatable();
                }
            })
        }));
    }

    /// Legacy top-level lambda resolution computes its return type after the body.
    pub fn transform_anonymous_function_body(&mut self, expr: ExprId, d: DeclId, receiver: Option<TypeId>, expected_return: Option<TypeId>) -> TypeId {
        self.resolve_anonymous_function_body(expr, d, receiver, expected_return);
        let mut returns = Vec::new();
        if let DeclKind::AnonymousFunction(f) = &self.arena.decls[d.idx()].kind {
            if let Some(body) = f.body {
                self.collect_return_expressions(body.root, d, &mut returns);
                if let Some(last) = self.last_expression(body.root) {
                    if !matches!(self.kind(last), ExprKind::Return { .. }) {
                        returns.push(last);
                    }
                }
            }
        }
        // `computeReturnType`
        if let Some(t) = expected_return {
            if self.is_unit_or_flexible_unit(t) {
                return t;
            }
        }
        let types: Vec<TypeId> = returns.iter().filter_map(|e| self.ty(*e)).collect();
        if types.is_empty() {
            return self.builtin_types().unit;
        }
        // The lambdas of unresolved calls come here (`analyze_remaining_lambda_arguments`): their
        // bodies are resolved in the dependent mode, and nothing completes the calls among their
        // return expressions afterwards (upstream completes them with the error candidate's
        // system). A result type that still holds a type variable of such a call has no common
        // supertype with the others (`intersectTypes` of no constructors); the lambda's return
        // type is unknown then.
        if types.iter().any(|t| ktrs_sema::typesystem::type_utils::contains(*t, &mut |x| matches!(x.kind(), TypeKind::TypeVariable { .. }))) {
            return TypeId::error(ErrorKind::Other("lambda result of an uncompleted call".into()));
        }
        ktrs_sema::typesystem::common_supertype::common_super_type(self.ctx, &types)
    }

    /// The results of `return@lambda` expressions in a lambda body.
    fn collect_return_expressions(&self, root: ExprId, lambda: DeclId, out: &mut Vec<ExprId>) {
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            match &self.kind(e) {
                ExprKind::Return { target: ktrs_sema::hir::ReturnTarget::AnonymousFunction(DeclRef::Local(t)), result } if *t == lambda => {
                    out.push(*result);
                }
                _ => {}
            }
            super::model::for_each_child(self.kind(e), &mut |c| stack.push(c));
        }
    }
}

/// `ConeKotlinType` of a lambda: `(Suspend)FunctionN<[R,] P..., Return>`.
pub fn construct_function_type(kind: FunctionTypeKind, receiver: Option<TypeId>, params: &[TypeId], return_type: TypeId) -> TypeId {
    let mut args: Args = Args::new();
    if let Some(r) = receiver {
        args.push(Projection::Invariant(r));
    }
    for p in params {
        args.push(Projection::Invariant(*p));
    }
    args.push(Projection::Invariant(return_type));
    let arity = params.len() + usize::from(receiver.is_some());
    let mut attrs = Attrs::default();
    if receiver.is_some() {
        attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
    }
    TypeId::class_with_attrs(kind.numbered_class_id(arity), args, false, attrs)
}

impl ResolutionModeExt for ResolutionMode {
    fn with_expected_type_or_independent(t: Option<TypeId>) -> ResolutionMode {
        match t {
            Some(t) => ResolutionMode::with_expected_type(t),
            None => ResolutionMode::ContextIndependent,
        }
    }
}

/// `withExpectedType(typeRef)`: `ContextIndependent` for implicit type refs.
pub trait ResolutionModeExt {
    fn with_expected_type_or_independent(t: Option<TypeId>) -> ResolutionMode;
}

#[allow(unused)]
fn is_class(k: ClassKind) -> bool {
    k == ClassKind::Class
}

#[allow(unused)]
fn unused(_: &AnonymousFunctionDecl, _: TypeKind) {}

/// The raw argument expressions of an annotation call.
fn arguments_of(kind: &ExprKind) -> Vec<ExprId> {
    match kind {
        ExprKind::AnnotationCall { arguments, .. } => arguments.iter().map(|a| a.expr).collect(),
        _ => Vec::new(),
    }
}

/// The annotation calls in the header of a declaration other than its own: those of its type
/// refs (nested ones included), of its receiver and of its type parameters with their bounds.
/// Value parameters are declarations of their own.
fn header_type_annotations<'a>(
    decl: &'a ktrs_sema::hir::Decl,
    decl_of: &dyn Fn(DeclId) -> &'a ktrs_sema::hir::Decl,
    type_ref: &dyn Fn(ktrs_sema::hir::TypeRefId) -> &'a ktrs_sema::hir::TypeRef,
) -> Vec<ExprId> {
    let mut out = Vec::new();
    let type_parameters = |ps: &[DeclId], out: &mut Vec<ExprId>| {
        for &p in ps {
            let decl = decl_of(p);
            out.extend(decl.annotations.iter().copied());
            if let DeclKind::TypeParameter(tp) = &decl.kind {
                for &b in &tp.bounds {
                    type_ref_annotations(type_ref, b, out);
                }
            }
        }
    };
    let receiver = |r: &Option<ktrs_sema::hir::ReceiverParameter>, out: &mut Vec<ExprId>| {
        if let Some(r) = r {
            out.extend(r.annotations.iter().copied());
            type_ref_annotations(type_ref, r.type_ref, out);
        }
    };
    match &decl.kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => {
            type_parameters(&c.type_parameters, &mut out);
            for &t in &c.super_types {
                type_ref_annotations(type_ref, t, &mut out);
            }
        }
        DeclKind::TypeAlias { type_parameters: ps, expanded, .. } => {
            type_parameters(ps, &mut out);
            type_ref_annotations(type_ref, *expanded, &mut out);
        }
        DeclKind::Function(f) => {
            type_parameters(&f.type_parameters, &mut out);
            receiver(&f.receiver, &mut out);
            type_ref_annotations(type_ref, f.return_type, &mut out);
        }
        DeclKind::Property(p) => {
            type_parameters(&p.type_parameters, &mut out);
            receiver(&p.receiver, &mut out);
            if p.from_parameter.is_none() {
                type_ref_annotations(type_ref, p.return_type, &mut out);
            }
        }
        DeclKind::ValueParameter(p) => type_ref_annotations(type_ref, p.type_ref, &mut out),
        _ => {}
    }
    out
}

/// The annotation calls of a type ref and of the type refs nested in it.
pub(super) fn type_ref_annotations<'a>(type_ref: &dyn Fn(ktrs_sema::hir::TypeRefId) -> &'a ktrs_sema::hir::TypeRef, t: ktrs_sema::hir::TypeRefId, out: &mut Vec<ExprId>) {
    use ktrs_sema::hir::{TypeProjectionRef, TypeRefKind};
    let tr = type_ref(t);
    out.extend(tr.annotations.iter().copied());
    match &tr.kind {
        TypeRefKind::User { qualifier, .. } => {
            for part in qualifier {
                for a in &part.type_arguments {
                    match a {
                        TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _) => type_ref_annotations(type_ref, *t, out),
                        TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => {}
                    }
                }
            }
        }
        TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
            for t in receiver.iter().chain(context_parameters.iter()) {
                type_ref_annotations(type_ref, *t, out);
            }
            for p in parameters {
                type_ref_annotations(type_ref, p.type_ref, out);
            }
            type_ref_annotations(type_ref, *return_type, out);
        }
        TypeRefKind::Intersection { left, right, .. } => {
            type_ref_annotations(type_ref, *left, out);
            type_ref_annotations(type_ref, *right, out);
        }
        TypeRefKind::Union { types, .. } => {
            for t in types {
                type_ref_annotations(type_ref, *t, out);
            }
        }
        TypeRefKind::Error { partially_resolved, .. } => {
            if let Some(t) = partially_resolved {
                type_ref_annotations(type_ref, *t, out);
            }
        }
        TypeRefKind::Implicit
        | TypeRefKind::ImplicitBuiltin(_)
        | TypeRefKind::ImplicitNullableAny
        | TypeRefKind::Dynamic { .. }
        | TypeRefKind::Generated { .. }
        | TypeRefKind::TypeParameter(_)
        | TypeRefKind::Resolved(_) => {}
    }
}
