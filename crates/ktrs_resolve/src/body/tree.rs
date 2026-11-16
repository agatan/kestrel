//! Accessors of the resolved tree used by the transformers (the FIR properties
//! `calleeReference`, `explicitReceiver`, `argumentList`, ... of resolvable expressions), and
//! temporary variables (`generateTemporaryVariable`, `generateExplicitReceiverTemporaryVariable`
//! of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/TransformUtils.kt
//! from the Kotlin project, Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0. Modified: translated to Rust).

use ktrs_sema::hir::{
    Argument, Decl, DeclId, DeclKind, DeclOrigin, DeclRef, ExprId, ExprKind, Modifiers, PropertyDecl, Reference, ResolvedAccess, ResolvedSymbol,
    Source, TypeRef, TypeRefKind,
};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Signature};
use ktrs_sema::types::TypeId;

use super::transformer::BodyResolver;

impl BodyResolver {
    /// `calleeReference` of a resolvable expression.
    pub fn callee_of(&self, id: ExprId) -> Option<&Reference> {
        match self.kind(id) {
            ExprKind::QualifiedAccess { callee, .. }
            | ExprKind::Call { callee, .. }
            | ExprKind::CallableReference { callee, .. }
            | ExprKind::ComponentCall { callee, .. }
            | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
            // An annotation call being resolved (`resolve_and_complete_annotation_call`).
            ExprKind::AnnotationCall { resolved: Some(r), .. } => Some(&r.callee),
            _ => None,
        }
    }

    /// `replaceCalleeReference`.
    pub fn set_callee(&mut self, id: ExprId, r: Reference) {
        match &mut self.e_mut(id).kind {
            ExprKind::QualifiedAccess { callee, .. }
            | ExprKind::Call { callee, .. }
            | ExprKind::CallableReference { callee, .. }
            | ExprKind::ComponentCall { callee, .. }
            | ExprKind::DelegatedConstructorCall { callee, .. } => *callee = r,
            ExprKind::AnnotationCall { resolved: Some(a), .. } => a.callee = r,
            other => panic!("replaceCalleeReference on {other:?}"),
        }
    }

    /// `explicitReceiver`.
    pub fn explicit_receiver_of(&self, id: ExprId) -> Option<ExprId> {
        match self.kind(id) {
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => {
                *explicit_receiver
            }
            ExprKind::ComponentCall { receiver, .. } => Some(*receiver),
            _ => None,
        }
    }

    /// `replaceExplicitReceiver`.
    pub fn set_explicit_receiver(&mut self, id: ExprId, r: Option<ExprId>) {
        match &mut self.e_mut(id).kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => {
                *explicit_receiver = r
            }
            ExprKind::ComponentCall { receiver, .. } => *receiver = r.expect("component call receiver"),
            other => panic!("replaceExplicitReceiver on {other:?}"),
        }
    }

    /// The resolution results of a resolvable expression, created on demand.
    pub fn access_mut(&mut self, id: ExprId) -> &mut ResolvedAccess {
        let slot = match &mut self.e_mut(id).kind {
            ExprKind::QualifiedAccess { resolved, .. }
            | ExprKind::Call { resolved, .. }
            | ExprKind::CallableReference { resolved, .. }
            | ExprKind::ComponentCall { resolved, .. }
            | ExprKind::DelegatedConstructorCall { resolved, .. } => resolved,
            other => panic!("not a resolvable expression: {other:?}"),
        };
        slot.get_or_insert_with(Default::default)
    }

    pub fn access(&self, id: ExprId) -> Option<&ResolvedAccess> {
        match self.kind(id) {
            ExprKind::QualifiedAccess { resolved, .. }
            | ExprKind::Call { resolved, .. }
            | ExprKind::CallableReference { resolved, .. }
            | ExprKind::ComponentCall { resolved, .. }
            | ExprKind::DelegatedConstructorCall { resolved, .. } => resolved.as_deref(),
            _ => None,
        }
    }

    /// `argumentList is FirResolvedArgumentList`.
    pub fn has_argument_mapping(&self, id: ExprId) -> bool {
        self.access(id).is_some_and(|a| a.argument_mapping.is_some())
    }

    /// The raw argument list of a call.
    pub fn raw_arguments_of(&self, id: ExprId) -> Option<Vec<Argument>> {
        match self.kind(id) {
            ExprKind::Call { arguments, .. } | ExprKind::DelegatedConstructorCall { arguments, .. } | ExprKind::AnnotationCall { arguments, .. } => {
                Some(arguments.to_vec())
            }
            _ => None,
        }
    }

    pub fn set_raw_arguments(&mut self, id: ExprId, args: Vec<Argument>) {
        match &mut self.e_mut(id).kind {
            ExprKind::Call { arguments, .. } | ExprKind::DelegatedConstructorCall { arguments, .. } | ExprKind::AnnotationCall { arguments, .. } => {
                *arguments = args.into()
            }
            other => panic!("not a call: {other:?}"),
        }
    }

    /// `calleeReference.toResolvedCallableSymbol()`.
    pub fn resolved_callable(&self, id: ExprId) -> Option<CallableSymbol> {
        match self.callee_of(id)? {
            Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some(*c),
            _ => None,
        }
    }

    /// Whether the resolved callee of a call has a contract (`FirContractDescriptionOwner.
    /// contractDescription != null`).
    pub fn resolved_callee_has_contract(&self, id: ExprId) -> bool {
        self.resolved_callable(id).is_some_and(|c| crate::body::implicit::has_contract(self, c))
    }

    /// `unwrapSmartcastExpression`.
    pub fn unwrap_smartcast_expression(&self, id: ExprId) -> ExprId {
        match self.kind(id) {
            ExprKind::SmartCast { original, .. } => *original,
            _ => id,
        }
    }

    /// `unwrapExpression` (smart casts, desugared assignment value references).
    pub fn unwrap_expression(&self, id: ExprId) -> ExprId {
        match self.kind(id) {
            ExprKind::SmartCast { original, .. } => self.unwrap_expression(*original),
            ExprKind::DesugaredAssignmentValueReference { expression } => self.unwrap_expression(*expression),
            _ => id,
        }
    }

    /// The resolved signature of a callable (`None` while not resolved).
    pub fn signature_of(&self, c: CallableSymbol) -> Option<&'static Signature> {
        c.data().signature.get()
    }

    /// The variable an expression refers to (`toResolvedVariableSymbol`, or the candidate
    /// symbol of a not yet completed access).
    pub fn variable_symbol_of(&self, id: ExprId) -> Option<CallableSymbol> {
        let id = self.unwrap_smartcast_expression(id);
        let c = self.resolved_callable(id).or_else(|| self.candidate_symbol(id))?;
        matches!(
            c.kind(),
            CallableKind::Property | CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::Field | CallableKind::SyntheticProperty | CallableKind::EnumEntry
        )
        .then_some(c)
    }

    /// `FirVariable.isVar`.
    pub fn is_var(&self, c: CallableSymbol) -> bool {
        use ktrs_sema::symbols::status_flags as sf;
        match c.kind() {
            CallableKind::LocalVariable | CallableKind::Property | CallableKind::Field => {
                if let Some(st) = c.data().status.get() {
                    return st.has(sf::IS_VAR);
                }
                match c.data().origin {
                    ktrs_sema::symbols::Origin::Local { .. } | ktrs_sema::symbols::Origin::Source { .. } => self.local_or_source_is_var(c),
                    _ => false,
                }
            }
            CallableKind::SyntheticProperty => c.data().accessors.get().is_some_and(|a| a.setter.is_some()),
            _ => false,
        }
    }

    fn local_or_source_is_var(&self, c: CallableSymbol) -> bool {
        match c.data().origin {
            ktrs_sema::symbols::Origin::Local { file, body, decl, .. } if file == self.file.id && Some(body) == self.body_id => {
                matches!(&self.arena.decls[decl.idx()].kind, DeclKind::Property(p) if p.is_var)
            }
            ktrs_sema::symbols::Origin::Source { file, decl, .. } => matches!(&self.r.hir_file(file).decl(decl).kind, DeclKind::Property(p) if p.is_var),
            _ => false,
        }
    }

    /// The type of the delegate expression of a property (`delegateFieldSymbol.fir.delegate!!.resolvedType`).
    pub fn delegate_expression_type(&self, property: DeclRef) -> TypeId {
        let decl = self.decl(property);
        let DeclKind::Property(p) = &decl.kind else { panic!("delegate field of a non-property") };
        let Some(code) = p.delegate else { return TypeId::error(ktrs_sema::types::ErrorKind::Other("no delegate".into())) };
        match property {
            DeclRef::Local(_) => self.ty(code.root).unwrap_or_else(|| TypeId::error(ktrs_sema::types::ErrorKind::Other("unresolved delegate".into()))),
            DeclRef::File(_) => match self.arena_of(Some(code.body)) {
                Some(b) => b.expr(code.root).ty.unwrap_or_else(|| TypeId::error(ktrs_sema::types::ErrorKind::Other("unresolved delegate".into()))),
                None => TypeId::error(ktrs_sema::types::ErrorKind::Other("unresolved delegate".into())),
            },
        }
    }

    /// `generateTemporaryVariable(name, initializer, typeRef)`: a local `val` declared in the
    /// current arena, resolved (its symbol created and stored in the local scope).
    pub fn generate_temporary_variable(&mut self, name: Name, initializer: ExprId, ty: TypeId, source: Source) -> DeclId {
        let type_ref = self.alloc_type_ref(TypeRef { source, kind: TypeRefKind::Resolved(ty), annotations: Default::default(), ty: Some(ty) });
        let decl = Decl {
            source,
            name,
            origin: DeclOrigin::Source,
            modifiers: Modifiers::default().with(Modifiers::LOCAL),
            annotations: Vec::new().into(),
            kind: DeclKind::Property(PropertyDecl {
                is_var: false,
                type_parameters: Vec::new().into(),
                receiver: None,
                context_parameters: Vec::new().into(),
                return_type: type_ref,
                initializer: Some(ktrs_sema::hir::Code { body: self.body_id.expect("temporary variable outside a body"), root: initializer }),
                delegate: None,
                getter: None,
                setter: None,
                backing_field: None,
                is_local: true,
                from_parameter: None,
                is_destructuring_container: false,
                destructuring_container: None,
                is_catch_parameter: false,
                is_for_loop_parameter: false,
                component_function: None,
            }),
        };
        let d = self.alloc_decl(decl);
        let sym = self.create_local_variable_symbol(d, name, CallableKind::LocalVariable);
        let _ = sym.data().return_type.set(ty);
        self.context.store_variable(name, sym);
        d
    }

    /// `generateExplicitReceiverTemporaryVariable`: `val <receiver> = a` for `a.b += c` /
    /// `a.b++` when `a` is not a stable reference (e.g. a call).
    pub fn generate_explicit_receiver_temporary_variable(&mut self, expression: ExprId, source: Source) -> Option<DeclId> {
        let receiver = match self.kind(expression) {
            ExprKind::QualifiedAccess { explicit_receiver: Some(r), .. } => *r,
            _ => return None,
        };
        let unwrapped = self.unwrap_smartcast_expression(receiver);
        let stable = match self.kind(unwrapped) {
            ExprKind::ResolvedQualifier(_) | ExprKind::Literal { .. } => true,
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(_), .. } => true,
            ExprKind::QualifiedAccess { .. } => self.variable_symbol_of(unwrapped).is_some_and(|v| !self.is_var(v)) && self.explicit_receiver_of(unwrapped).is_none(),
            _ => false,
        };
        if stable {
            return None;
        }
        let t = self.resolved_type(receiver);
        let tmp = self.generate_temporary_variable(Name::new("<receiver>"), receiver, t, source);
        let access = self.temporary_variable_access(tmp, source);
        self.set_explicit_receiver(expression, Some(access));
        Some(tmp)
    }

    /// `FirProperty.toQualifiedAccess()`: a resolved access to a temporary variable.
    pub fn temporary_variable_access(&mut self, decl: DeclId, source: Source) -> ExprId {
        let name = self.arena.decls[decl.idx()].name;
        let sym = match self.local_symbol(decl) {
            Some(super::LocalSymbol::Callable(c)) => c,
            other => panic!("temporary variable {decl:?} has symbol {other:?}"),
        };
        let ty = self.return_type_of(sym);
        self.alloc(
            source,
            ExprKind::QualifiedAccess {
                callee: Reference::ResolvedNamed { name, symbol: ResolvedSymbol::Callable(sym), kind: ktrs_sema::hir::ResolvedReferenceKind::Plain, source },
                explicit_receiver: None,
                type_arguments: Vec::new().into(),
                resolved: None,
            },
            Some(ty),
        )
    }
}
