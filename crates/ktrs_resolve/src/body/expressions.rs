//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! FirExpressionsResolveTransformer.kt and `typeFromCallee`/`typeFromSymbol` of compiler/fir/
//! resolve/src/org/jetbrains/kotlin/fir/resolve/ResolveUtils.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Not ported: context-sensitive resolution and its IDE hints, assign alterer and call
//! refinement extensions (compiler plugins), REPL nodes, array literal resolution of the
//! pre-collection-literals language versions inside annotations (arguments are resolved in the
//! regular way), lookup tracking.

use ktrs_sema::hir::{
    Argument, ArgumentKind, AugmentedOperator, CallOrigin, Desugaring, ExprId, ExprKind, IncDecElement, LiteralKind, LiteralValue, Reference,
    ResolvedReferenceKind, ResolvedSymbol, Source, SrcKind, Stmt, ThisOwner, TypeOperator,
};
use ktrs_sema::name::Name;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, CallableSymbol};
use ktrs_sema::types::{Args, ErrorKind, Projection, TypeId, TypeKind};
use ktrs_sema::typesystem::integer_literals;
use ktrs_sema::typesystem::LanguageFeature;

use super::mode::ResolutionMode;
use crate::tower_data::{ImplicitBoundSymbol, ImplicitValueKind, InaccessibleReceiverKind};

use super::cone::{ConeDiagnostic, DiagnosticKind};
use super::transformer::BodyResolver;
use super::LocalSymbol;
use ktrs_sema::hir::DeclKind;

/// `CallResolutionMode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallResolutionMode {
    Regular,
    /// The explicit receiver of `provideDelegate` is already resolved.
    ProvideDelegate,
    /// Resolution of one option of an augmented assignment: no receiver/argument
    /// transformation, no completion.
    OptionForAugmentedAssignment,
}

impl BodyResolver {
    // ------------------------------------------------------------------ literals

    /// `ConstantValueKind.expectedConeType`.
    pub fn literal_kind_type(&self, kind: LiteralKind) -> TypeId {
        let t = self.builtin_types();
        let ids = standard_class_ids();
        let class = |c| TypeId::class(c, Args::new(), false);
        match kind {
            LiteralKind::Null => t.nullable_nothing,
            LiteralKind::Boolean => t.boolean,
            LiteralKind::Char => t.char,
            LiteralKind::Byte => t.byte,
            LiteralKind::Short => t.short,
            LiteralKind::Int | LiteralKind::IntegerLiteral => t.int,
            LiteralKind::Long => t.long,
            LiteralKind::UnsignedByte => class(ids.ubyte),
            LiteralKind::UnsignedShort => class(ids.ushort),
            LiteralKind::UnsignedInt | LiteralKind::UnsignedIntegerLiteral => class(ids.uint),
            LiteralKind::UnsignedLong => class(ids.ulong),
            LiteralKind::Float => t.float,
            LiteralKind::Double => t.double,
            LiteralKind::String => t.string,
            LiteralKind::Error => TypeId::error(ErrorKind::Other("error literal".into())),
        }
    }

    /// `transformLiteralExpression`.
    pub fn transform_literal_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::Literal { kind, value, .. } = self.kind(id).clone() else { unreachable!() };
        let ty = match kind {
            LiteralKind::IntegerLiteral | LiteralKind::UnsignedIntegerLiteral => {
                let v = match value {
                    LiteralValue::Integer(v) => v,
                    other => panic!("integer literal with value {other:?}"),
                };
                let is_unsigned = kind == LiteralKind::UnsignedIntegerLiteral;
                let r = self.r;
                let session = self.session;
                let expression_type =
                    integer_literals::create_constant(v, is_unsigned, |t| t.class_id().is_some_and(|c| r.class_like(session, c).is_some()));
                let expected = mode.expected_type();
                match expression_type.kind() {
                    TypeKind::Error { .. } => expression_type,
                    TypeKind::Class { .. } => {
                        self.replace_literal_kind(id, expression_type);
                        expression_type
                    }
                    _ => match &mode {
                        ResolutionMode::ReceiverResolution { for_callable_reference: false } => {
                            integer_literals::create_operator(is_unsigned, false)
                        }
                        ResolutionMode::WithExpected(_)
                        | ResolutionMode::ContextIndependent
                        | ResolutionMode::AssignmentLValue
                        | ResolutionMode::ReceiverResolution { .. } => {
                            let expected = expected.map(|t| self.fully_expanded_type(t));
                            let approximated = integer_literals::get_approximated_type(expression_type, expected);
                            self.replace_literal_kind(id, approximated);
                            approximated
                        }
                        _ => expression_type,
                    },
                }
            }
            _ => self.literal_kind_type(kind),
        };
        let lr = self.xref(id);
        self.with_dfa(|d, h| d.exit_literal_expression(h, lr));
        self.set_ty(id, ty);
        if ty.is_error() {
            // `buildErrorExpression { expression = literalExpression; diagnostic = ... }`: the
            // diagnostic of an integer literal out of range is reported by the raw builder.
            let source = self.e(id).source;
            // `diagnostic = resolvedType.diagnostic`: of the integer literal types only
            // "Unsigned integers need stdlib" (`ConeIntegerLiteralConstantTypeImpl.create`) is an error.
            let diagnostic_kind = match kind {
                LiteralKind::UnsignedIntegerLiteral => ktrs_sema::hir::DiagnosticKind::UnsignedNumbersAreNotPresent,
                _ => ktrs_sema::hir::DiagnosticKind::Other,
            };
            let d = ktrs_sema::hir::Diagnostic::new(diagnostic_kind, "literal type");
            return self.alloc(source, ExprKind::Error { diagnostic: d, expression: Some(id), non_expression: None }, Some(ty));
        }
        id
    }

    fn replace_literal_kind(&mut self, id: ExprId, t: TypeId) {
        let ids = standard_class_ids();
        let Some(c) = t.class_id() else { return };
        let k = if c == ids.int {
            LiteralKind::Int
        } else if c == ids.long {
            LiteralKind::Long
        } else if c == ids.byte {
            LiteralKind::Byte
        } else if c == ids.short {
            LiteralKind::Short
        } else if c == ids.uint {
            LiteralKind::UnsignedInt
        } else if c == ids.ulong {
            LiteralKind::UnsignedLong
        } else if c == ids.ubyte {
            LiteralKind::UnsignedByte
        } else if c == ids.ushort {
            LiteralKind::UnsignedShort
        } else {
            return;
        };
        if let ExprKind::Literal { kind, .. } = &mut self.e_mut(id).kind {
            *kind = k;
        }
    }

    /// `transformStringConcatenationCall`.
    pub fn transform_string_concatenation_call(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::StringConcatenation { arguments, .. } = self.kind(id).clone() else { unreachable!() };
        self.dfa.enter_string_concatenation_call();
        let mut out = Vec::with_capacity(arguments.len());
        for a in arguments {
            out.push(self.transform_expr(a, ResolutionMode::ContextIndependent));
        }
        if let ExprKind::StringConcatenation { arguments, .. } = &mut self.e_mut(id).kind {
            *arguments = out.into();
        }
        let t = self.builtin_types().string;
        self.set_ty(id, t);
        let sr = self.xref(id);
        self.with_dfa(|d, h| d.exit_string_concatenation_call(h, sr));
        id
    }

    // ------------------------------------------------------------------ qualified access

    /// `transformQualifiedAccessExpression(qualifiedAccessExpression, data)`.
    pub fn transform_qualified_access_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.transform_qualified_access_expression_impl(id, mode, false, false)
    }

    /// `transformQualifiedAccessExpression(..., isUsedAsReceiver, isUsedAsGetClassReceiver, ...)`.
    pub fn transform_qualified_access_expression_impl(&mut self, id: ExprId, mode: ResolutionMode, is_used_as_receiver: bool, is_used_as_get_class_receiver: bool) -> ExprId {
        let callee = match self.kind(id) {
            ExprKind::QualifiedAccess { callee, .. } => callee.clone(),
            _ => return self.transform_expr(id, mode),
        };
        if self.has_resolved_type(id) && !matches!(callee, Reference::Named { .. }) {
            return id;
        }
        self.transform_annotations_of(id);
        let result = match callee {
            Reference::This { label, source } => self.transform_this_reference(id, label, source, &mode),
            Reference::ImplicitThis(target) => {
                let (bound, ty) = match target {
                    ktrs_sema::hir::ImplicitThisTarget::ExtensionReceiver(r) => {
                        let sym = match self.decl_ref_symbol(r) {
                            Some(LocalSymbol::Callable(c)) => c,
                            other => panic!("implicit this of {r:?} bound to {other:?}"),
                        };
                        let ty = self.signature_of(sym).and_then(|s| s.receiver).unwrap_or_else(|| TypeId::error(ErrorKind::Other("no receiver".into())));
                        (ThisOwner::ExtensionReceiver(sym), ty)
                    }
                    ktrs_sema::hir::ImplicitThisTarget::Class(c) => match self.r.class_like(self.session, c) {
                        Some(sym) => (ThisOwner::Class(sym), crate::member_scopes::default_type(sym)),
                        None => (ThisOwner::Class(self.context.containing_class_declarations.last().copied().expect("class")), TypeId::error(ErrorKind::UnresolvedType(c.to_string().into()))),
                    },
                };
                self.set_callee(id, Reference::BoundThis(Box::new(ktrs_sema::hir::BoundThis { label: None, bound: Some(bound), is_implicit: true, diagnostic: None, source: Source::NONE })));
                self.set_ty(id, ty);
                id
            }
            Reference::Super { .. } => {
                // A `super` that is not the receiver of a call (handled in `transformExplicitReceiverOf`).
                let containing_call = self.containing_safe_call_expression.and_then(|sc| match self.kind(sc) {
                    ExprKind::SafeCall { receiver, selector, .. } if *receiver == id => Some(*selector),
                    _ => None,
                });
                self.transform_super_receiver(id, containing_call)
            }
            Reference::DelegateField { property, .. } => {
                let t = self.delegate_expression_type(property);
                self.set_ty(id, t);
                id
            }
            Reference::Resolved { name, target, source } => {
                let symbol = match self.decl_ref_symbol(target) {
                    Some(LocalSymbol::Callable(c)) => ResolvedSymbol::Callable(c),
                    Some(LocalSymbol::Class(c)) => ResolvedSymbol::Class(c),
                    Some(LocalSymbol::TypeParameter(p)) => ResolvedSymbol::TypeParameter(p),
                    None => panic!("reference to {target:?} ({name}) before its declaration was resolved"),
                };
                self.set_callee(id, Reference::ResolvedNamed { name, symbol, kind: ResolvedReferenceKind::Plain, source });
                self.store_type_from_callee(id, false);
                id
            }
            Reference::ToSymbol(_) => {
                let t = TypeId::error(ErrorKind::Other("symbol reference".into()));
                self.set_ty(id, t);
                id
            }
            Reference::ResolvedNamed { .. } | Reference::ResolvedError(_) | Reference::ConeError { .. } | Reference::Error { .. } => {
                if !self.has_resolved_type(id) {
                    self.store_type_from_callee(id, false);
                }
                id
            }
            Reference::BoundThis(_) | Reference::WithCandidate { .. } => id,
            Reference::Named { .. } => {
                self.transform_type_arguments_of(id);
                let transformed = self.resolve_variable_access_and_select_candidate(id, is_used_as_receiver, is_used_as_get_class_receiver, &mode);
                // `buildResolvedQualifierForClass(..., annotations = qualifiedAccess.annotations)`.
                if transformed != id && matches!(self.kind(transformed), ExprKind::ResolvedQualifier(_)) {
                    if let Some(a) = self.arena.expr_annotations.get(&id).cloned() {
                        self.arena.expr_annotations.insert(transformed, a);
                    }
                }
                if self.has_candidate(transformed) {
                    self.complete_call(transformed, &mode, false)
                } else {
                    transformed
                }
            }
        };
        self.cfa_access_in_do_while_condition(result);
        self.add_smartcast_if_needed(result, &mode)
    }

    /// The `FirThisReference` branch of `transformQualifiedAccessExpression`.
    fn transform_this_reference(&mut self, id: ExprId, label: Option<Name>, source: Source, mode: &ResolutionMode) -> ExprId {
        let all_matching = self.context.tower_data_context().implicit_value_storage.get(label);
        let mut diagnostic: Option<ConeDiagnostic> = None;
        let implicit_receiver = if all_matching.len() == 1 {
            Some(all_matching[0].clone())
        } else if all_matching.len() > 1 {
            let label_text = label.map(|l| l.to_string()).unwrap_or_else(|| "null".into());
            let almost_all_anonymous = all_matching
                .iter()
                .filter(|v| matches!(v.bound_symbol.referenced_member_symbol(), crate::tower_data::ImplicitOwner::Callable(c) if c.kind() == CallableKind::AnonymousFunction))
                .count()
                >= all_matching.len() - 1;
            let d = if almost_all_anonymous {
                ConeDiagnostic::simple(format!("Clashing this@{label_text}"), DiagnosticKind::LabelNameClash)
            } else {
                ConeDiagnostic::simple(format!("Ambiguous this@{label_text}"), DiagnosticKind::AmbiguousLabel)
            };
            let is_ambiguous = d.simple_kind() == Some(DiagnosticKind::AmbiguousLabel);
            let t = self.error_type(&d);
            if is_ambiguous {
                let diag = self.cone(d);
                self.set_callee(id, Reference::BoundThis(Box::new(ktrs_sema::hir::BoundThis { label, bound: None, is_implicit: false, diagnostic: Some(diag), source })));
                self.set_ty(id, t);
                return id;
            }
            diagnostic = Some(d);
            all_matching.last().cloned()
        } else {
            None
        };
        let bound = implicit_receiver.as_ref().map(|r| this_owner(r.bound_symbol));
        let result_type = match &implicit_receiver {
            Some(r) if matches!(r.kind, ImplicitValueKind::Inaccessible(_)) => {
                let d = match r.kind {
                    ImplicitValueKind::Inaccessible(InaccessibleReceiverKind::OuterClassOfNonInner) => match r.bound_symbol {
                        ImplicitBoundSymbol::Class(c) => ConeDiagnostic::InaccessibleOuterClass(c),
                        _ => unreachable!(),
                    },
                    _ => ConeDiagnostic::InstanceAccessBeforeSuperCall { target: "<this>".into() },
                };
                let t = self.error_type(&d);
                diagnostic = Some(d);
                t
            }
            Some(r) => r.original_type(),
            None => {
                let d = match label {
                    Some(l) => ConeDiagnostic::simple(format!("Unresolved this@{l}"), DiagnosticKind::UnresolvedLabel),
                    None => ConeDiagnostic::simple("'this' is not defined in this context", DiagnosticKind::NoThis),
                };
                let t = self.error_type(&d);
                diagnostic = Some(d);
                t
            }
        };
        let diagnostic = diagnostic.map(|d| self.cone(d));
        self.set_callee(id, Reference::BoundThis(Box::new(ktrs_sema::hir::BoundThis { label, bound, is_implicit: false, diagnostic, source })));
        // `buildList { val myList: MutableList<String> = this }`: the constraint
        // `MutableList<Ev> <: MutableList<String>` for the lambda's inference session.
        if let (Some(expected), Some(crate::calls::completion::InferenceSession::Pcla(pcla))) = (mode.expected_type(), &self.inference_session) {
            pcla.add_subtype_constraint_if_compatible(result_type, expected);
        }
        self.set_ty(id, result_type);
        id
    }

    /// `transformSuperReceiver`.
    pub fn transform_super_receiver(&mut self, id: ExprId, containing_call: Option<ExprId>) -> ExprId {
        let Some(ExprKind::QualifiedAccess { callee: Reference::Super { label, super_type, source }, .. }) = Some(self.kind(id).clone()) else {
            return id;
        };
        let storage = self.context.tower_data_context().implicit_value_storage.clone();
        let last_dispatch_receiver = storage.last_dispatch_receiver();
        let implicit_receiver = match (label, &last_dispatch_receiver) {
            (Some(l), Some(_)) => {
                let possible = storage.get(Some(l));
                match possible.as_slice() {
                    [single] if single.kind == ImplicitValueKind::DispatchReceiver => Some(single.clone()),
                    _ => {
                        let d = if possible.len() >= 2 {
                            ConeDiagnostic::simple("Ambiguous label", DiagnosticKind::AmbiguousLabel)
                        } else {
                            ConeDiagnostic::simple("Unresolved label", DiagnosticKind::UnresolvedLabel)
                        };
                        return self.mark_super_reference_error(id, d, super_type, source);
                    }
                }
            }
            _ => last_dispatch_receiver.clone(),
        };
        if let Some(r) = &implicit_receiver {
            let receiver = self.implicit_receiver_expression_of(r);
            self.access_mut(id).dispatch_receiver = Some(receiver);
        }
        let super_types: Vec<TypeId> = match implicit_receiver.as_ref().map(|r| r.bound_symbol) {
            Some(ImplicitBoundSymbol::Class(c)) => self.r.supertypes(c).to_vec(),
            _ => Vec::new(),
        };
        let Some(_containing_call) = containing_call else {
            let d = ConeDiagnostic::simple("Super not allowed", DiagnosticKind::SuperNotAllowed);
            return self.mark_super_reference_error(id, d, super_type, source);
        };
        if implicit_receiver.is_none() || super_types.is_empty() {
            let last_is_inaccessible = storage.implicit_receivers().last().is_some_and(|r| r.is_inaccessible());
            let d = if last_is_inaccessible {
                ConeDiagnostic::InstanceAccessBeforeSuperCall { target: "<super>".into() }
            } else {
                ConeDiagnostic::simple("Super not available", DiagnosticKind::SuperNotAvailable)
            };
            return self.mark_super_reference_error(id, d, super_type, source);
        }
        let explicit = !matches!(self.arena.type_ref(super_type).kind, ktrs_sema::hir::TypeRefKind::Implicit);
        let result = if explicit {
            // `typeResolverTransformer.withBareTypes { transformTypeRef }`: `super<Generic>` names
            // the supertype without its arguments.
            let (type_ref_errors, diagnostics) = (self.body_type_ref_errors.len(), self.diagnostics.len());
            let declared = self.resolve_type_ref_in_body_with_bare_types(super_type).filter(|t| !t.is_error());
            let actual = declared.and_then(|t| {
                let t = self.fully_expanded_type(t);
                let class_id = t.class_id()?;
                let corresponding = super_types.iter().map(|s| self.fully_expanded_type(*s)).find(|s| s.class_id() == Some(class_id))?;
                // `superType == correspondingDeclaredSuperType`: `ConeClassLikeType.equals`, which does
                // not read attributes (the abbreviation of `class C : Alias()`).
                ((t.type_arguments().is_empty() && !corresponding.type_arguments().is_empty()) || ktrs_sema::typesystem::type_utils::cone_equals(t, corresponding)).then_some(corresponding)
            });
            match actual {
                Some(t) => t,
                None => {
                    // `superReference.replaceSuperTypeRef(errorTypeRef)`: the written type ref and
                    // its errors (an unresolved type argument) are gone.
                    self.body_type_ref_errors.truncate(type_ref_errors);
                    self.diagnostics.truncate(diagnostics);
                    let t = TypeId::error(ErrorKind::Other("Not a super type".into()));
                    let d = self.cone(ConeDiagnostic::simple("Not a super type", DiagnosticKind::NotASupertype));
                    self.body_type_ref_errors.push((super_type, d));
                    t
                }
            }
        } else {
            // `findTypesForSuperCandidates`: also with a single supertype, since a method of `Any`
            // that the supertype only declares abstractly is `Any`'s (`super.toString()` in a
            // class implementing an interface with `override fun toString(): String`).
            self.find_type_for_super_candidates(&super_types, _containing_call, super_type, source)
        };
        self.arena.type_refs[super_type.idx()].ty = Some(result);
        self.set_ty(id, result);
        id
    }

    fn mark_super_reference_error(&mut self, id: ExprId, d: ConeDiagnostic, super_type: ktrs_sema::hir::TypeRefId, source: Source) -> ExprId {
        let t = self.error_type(&d);
        let name = Name::new("<super>");
        let diag = self.cone(d);
        self.arena.type_refs[super_type.idx()].ty = Some(t);
        self.set_ty(id, t);
        self.set_callee(id, Reference::ConeError { name, diagnostic: diag, source });
        id
    }

    /// `typeFromCallee` + approximation (`storeTypeFromCallee`).
    pub fn store_type_from_callee(&mut self, id: ExprId, is_lhs_of_assignment: bool) {
        let t = self.type_from_callee(id);
        let approximated = if is_lhs_of_assignment {
            crate::body::implicit::approximate_to_sub_type_final(self, t)
        } else {
            crate::body::implicit::approximate_to_super_type_intermediate(self, t)
        };
        self.set_ty(id, approximated.unwrap_or(t));
    }

    /// `BodyResolveComponents.typeFromCallee(calleeReference)`.
    pub fn type_from_callee(&mut self, id: ExprId) -> TypeId {
        let callee = self.callee_of(id).cloned();
        match callee {
            // `ConeErrorType(diagnostic)`.
            Some(Reference::ConeError { diagnostic, .. }) => {
                let reason: Box<str> = "error reference".into();
                TypeId::error(if self.cone_diagnostics[diagnostic.idx()].makes_receiver_unresolvable() { ErrorKind::CannotBeResolved(reason) } else { ErrorKind::Other(reason) })
            }
            Some(Reference::Error { .. }) => TypeId::error(ErrorKind::Other("error reference".into())),
            Some(Reference::ResolvedNamed { symbol, .. }) => self.type_from_symbol(symbol),
            Some(Reference::ResolvedError(e)) => self.type_from_symbol(e.symbol),
            Some(Reference::This { label, .. }) => {
                let possible = self.context.tower_data_context().implicit_value_storage.get(label);
                match possible.len() {
                    1 => possible[0].ty(),
                    0 => TypeId::error(ErrorKind::Other("Unresolved this".into())),
                    _ => TypeId::error(ErrorKind::Other("Ambiguous this".into())),
                }
            }
            other => panic!("Failed to extract type from: {other:?}"),
        }
    }

    /// `typeFromSymbol`.
    pub fn type_from_symbol(&mut self, symbol: ResolvedSymbol) -> TypeId {
        match symbol {
            ResolvedSymbol::Callable(c) => self.return_type_of(c),
            ResolvedSymbol::Class(c) => crate::member_scopes::default_type(c),
            ResolvedSymbol::TypeParameter(p) => TypeId::type_parameter(p, false),
        }
    }

    /// `addSmartcastIfNeeded`: smart casts are applied by data flow analysis.
    pub fn add_smartcast_if_needed(&mut self, id: ExprId, mode: &ResolutionMode) -> ExprId {
        if matches!(mode, ResolutionMode::AssignmentLValue) {
            return id;
        }
        self.transform_expression_using_smartcast_info(id)
    }

    /// `transformQualifiedErrorAccessExpression`.
    /// The selector is resolved in the mode of the access (`transformSelector(this, data)`): a
    /// lambda selector of an argument (`foo(Int.{})`) is analyzed against its parameter type.
    pub fn transform_qualified_error_access_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::QualifiedErrorAccess { receiver, selector, .. } = self.kind(id).clone() else { unreachable!() };
        let selector = self.transform_expr(selector, mode);
        let receiver = self.transform_as_explicit_receiver(receiver, ResolutionMode::RECEIVER_RESOLUTION, false);
        if let ExprKind::QualifiedErrorAccess { receiver: r, selector: s, .. } = &mut self.e_mut(id).kind {
            *r = receiver;
            *s = selector;
        }
        let t = TypeId::error(ErrorKind::Other("qualified error access".into()));
        self.set_ty(id, t);
        id
    }

    /// `transformExpression` for `FirErrorExpression`: children are transformed, the type is an
    /// error type.
    pub fn transform_error_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::Error { expression, non_expression, .. } = self.kind(id).clone() else { unreachable!() };
        if let Some(e) = expression {
            // `transformElement`: `FirErrorExpressionImpl.transformChildren(transformer, data)`,
            // the wrapped expression is resolved in the mode of the error expression (a lambda
            // argument with a forbidden label is still the lambda of its call).
            let e2 = self.transform_expr(e, mode);
            if let ExprKind::Error { expression, .. } = &mut self.e_mut(id).kind {
                *expression = Some(e2);
            }
        }
        if let Some(s) = non_expression {
            let s2 = self.transform_stmt(s, ResolutionMode::ContextIndependent);
            if let ExprKind::Error { non_expression, .. } = &mut self.e_mut(id).kind {
                *non_expression = Some(s2);
            }
        }
        // `FirErrorExpressionImpl.coneTypeOrNull`: the wrapped expression's type (`(l1@ l2@ s)()`
        // invokes `s`), else an error type.
        let wrapped = match self.kind(id) {
            ExprKind::Error { expression: Some(e), .. } => self.ty(*e),
            _ => None,
        };
        if let Some(t) = wrapped {
            self.set_ty(id, t);
        } else if !self.has_resolved_type(id) {
            let t = TypeId::error(ErrorKind::Other("error expression".into()));
            self.set_ty(id, t);
        }
        id
    }

    /// `transformAsExplicitReceiver`.
    pub fn transform_as_explicit_receiver(&mut self, id: ExprId, mode: ResolutionMode, is_used_as_get_class_receiver: bool) -> ExprId {
        let is_property_access = matches!(self.kind(id), ExprKind::QualifiedAccess { callee: Reference::Named { .. } | Reference::Super { .. }, .. });
        let r = if is_property_access {
            self.transform_qualified_access_expression_impl(id, mode.clone(), true, is_used_as_get_class_receiver)
        } else {
            self.transform_expr(id, mode.clone())
        };
        if matches!(self.kind(r), ExprKind::Call { .. }) && self.resolved_callee_has_contract(r) {
            self.add_smartcast_if_needed(r, &mode)
        } else {
            r
        }
    }

    /// `transformExplicitReceiverOf` (FirAbstractBodyResolveTransformer utils): transforms the
    /// explicit receiver of a qualified access/call; `super` receivers are resolved against the
    /// containing call.
    pub fn transform_explicit_receiver_of(&mut self, id: ExprId) -> ExprId {
        let Some(receiver) = self.explicit_receiver_of(id) else { return id };
        let is_super = matches!(self.kind(receiver), ExprKind::QualifiedAccess { callee: Reference::Super { .. }, .. });
        let new = if is_super {
            self.transform_annotations_of(receiver);
            let r = self.transform_super_receiver(receiver, Some(id));
            if self.ty(r).is_some_and(|t| !t.is_error()) {
                self.transform_expression_using_smartcast_info(r)
            } else {
                r
            }
        } else {
            self.transform_as_explicit_receiver(receiver, ResolutionMode::RECEIVER_RESOLUTION, false)
        };
        self.set_explicit_receiver(id, Some(new));
        id
    }

    // ------------------------------------------------------------------ calls

    /// `transformFunctionCall`.
    pub fn transform_function_call(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.transform_function_call_internal(id, mode, CallResolutionMode::Regular)
    }

    /// `transformFunctionCallInternal`.
    pub fn transform_function_call_internal(&mut self, id: ExprId, mode: ResolutionMode, call_mode: CallResolutionMode) -> ExprId {
        let callee = self.callee_of(id).cloned().expect("call has a callee");
        if matches!(callee, Reference::ResolvedNamed { .. } | Reference::ResolvedError(_) | Reference::ConeError { .. } | Reference::Error { .. })
            && !self.has_resolved_type(id)
        {
            self.store_type_from_callee(id, false);
        }
        if matches!(callee, Reference::WithCandidate { .. }) {
            return id;
        }
        if !matches!(callee, Reference::Named { .. }) {
            if !matches!(callee, Reference::ResolvedNamed { .. }) && !self.has_argument_mapping(id) {
                self.transform_call_children_context_independent(id);
            }
            if !self.has_resolved_type(id) {
                let t = TypeId::error(ErrorKind::Other("unresolved callee".into()));
                self.set_ty(id, t);
            }
            return id;
        }
        self.transform_annotations_of(id);
        self.transform_type_arguments_of(id);
        let choosing_option = call_mode == CallResolutionMode::OptionForAugmentedAssignment;
        let r = self.xref(id);
        if !choosing_option {
            let lambdas = self.lambda_arguments_of(id);
            self.with_dfa(|d, h| d.enter_call_arguments(h, r, true, &lambdas));
            if call_mode != CallResolutionMode::ProvideDelegate {
                self.transform_explicit_receiver_of(id);
            }
            self.dfa.exit_call_explicit_receiver();
            match &mode {
                ResolutionMode::WithExpected(w) if self.context.is_inside_annotation_context && self.use_array_literal_resolution() => {
                    self.transform_call_arguments_inside_annotation_context(id, w)
                }
                _ => self.transform_call_arguments(id, ResolutionMode::CONTEXT_DEPENDENT),
            }
            self.with_dfa(|d, h| d.exit_call_arguments(h));
        }
        let result = self.resolve_call_and_select_candidate(id, &mode);
        let rr = self.xref(result);
        if !choosing_option {
            self.with_dfa(|d, h| d.enter_function_call(h, rr));
        }
        let completed = self.complete_call(result, &mode, choosing_option);
        let final_expr = self.transform_to_integer_operator_call_or_approximate_it_if_needed(completed, &mode);
        if !choosing_option {
            let fr = self.xref(final_expr);
            let full = mode.force_full_completion();
            // A `provideDelegate` candidate is dropped when unsuccessful: its receiver is the
            // delegate expression, whose lambdas belong to the delegate inference session.
            if full && call_mode != CallResolutionMode::ProvideDelegate {
                self.analyze_remaining_lambda_arguments(id);
            }
            self.with_dfa(|d, h| d.exit_function_call(h, fr, true, full));
        }
        // `result.addSmartcastIfNeeded(data)`: a call whose contract tells something about its
        // result (`condition implies returnsNotNull()`) is a smart cast expression.
        self.add_smartcast_if_needed(final_expr, &mode)
    }

    /// Lambda arguments that completion did not analyze (unresolved or error calls): their
    /// bodies are resolved with unknown parameter types, like postponed arguments of an error
    /// candidate.
    pub fn analyze_remaining_lambda_arguments(&mut self, call: ExprId) {
        // Analyzing a lambda may expose further lambdas (in calls of its body that are never
        // completed): repeat until every lambda of the tree is analyzed.
        while !self.pending_lambdas.is_empty() && self.analyze_remaining_lambda_arguments_once(call) {}
    }

    fn analyze_remaining_lambda_arguments_once(&mut self, call: ExprId) -> bool {
        let mut analyzed_any = false;
        let mut lambdas = Vec::new();
        let mut stack = vec![call];
        let mut visited = rustc_hash::FxHashSet::default();
        // The anonymous functions of the tree met so far (a `return` is met after its target).
        let mut inside: rustc_hash::FxHashSet<ktrs_sema::hir::DeclId> = rustc_hash::FxHashSet::default();
        // The call of which a lambda is an argument.
        let mut owners: rustc_hash::FxHashMap<ExprId, ExprId> = rustc_hash::FxHashMap::default();
        while let Some(e) = stack.pop() {
            if !visited.insert(e) {
                continue;
            }
            match self.kind(e) {
                // `return@l call { }` out of this tree: the returned expression is a return
                // argument of the lambda `l`, which is still being analyzed. It is resolved in
                // dependent mode when the return type of `l` is not known yet and completed with
                // the call `l` is an argument of, which analyzes its lambdas.
                ExprKind::Return { target: ktrs_sema::hir::ReturnTarget::AnonymousFunction(ktrs_sema::hir::DeclRef::Local(target)), .. } if !inside.contains(target) => {}
                ExprKind::AnonymousFunction(d) => {
                    inside.insert(*d);
                    lambdas.push(e);
                    // Calls in the body of an analyzed lambda may hold lambdas of their own.
                    if self.analyzed_lambdas.contains(&(self.body_id, *d)) {
                        if let DeclKind::AnonymousFunction(f) = &self.arena.decls[d.idx()].kind {
                            if let Some(b) = f.body {
                                stack.push(b.root);
                            }
                        }
                    }
                }
                ExprKind::Block { statements } => {
                    for s in statements {
                        if let ktrs_sema::hir::Stmt::Decl(d) = s {
                            if let DeclKind::Property(p) = &self.arena.decls[d.idx()].kind {
                                if let Some(i) = p.initializer {
                                    stack.push(i.root);
                                }
                            }
                        }
                    }
                    super::model::for_each_child(self.kind(e), &mut |c| stack.push(c));
                }
                k => super::model::for_each_child(k, &mut |c| stack.push(c)),
            }
            if let Some(args) = self.raw_arguments_of(e) {
                for a in &args {
                    owners.entry(a.expr).or_insert(e);
                }
                stack.extend(args.iter().map(|a| a.expr));
            }
        }
        lambdas.reverse();
        for expr in lambdas {
            let ExprKind::AnonymousFunction(d) = *self.kind(expr) else { continue };
            let a = ktrs_sema::hir::Argument { source: self.e(expr).source, kind: ArgumentKind::Positional, expr };
            if self.analyzed_lambdas.contains(&(self.body_id, d)) {
                continue;
            }
            let DeclKind::AnonymousFunction(f) = self.arena.decls[d.idx()].kind.clone() else { continue };
            // The parameter types of a lambda of an error candidate (an unresolved or inapplicable
            // call) are type variables that nothing fixes before its analysis
            // (`approximateLambdaInputType`: CANNOT_INFER_VALUE_PARAMETER_TYPE). Lambdas left here
            // for other reasons are not reported: their calls resolved, so kotlinc infers the types.
            let of_error_call = owners.get(&expr).is_some_and(|c| {
                matches!(self.callee_of(*c), Some(Reference::ConeError { .. } | Reference::ResolvedError(_) | Reference::WithCandidate { error: Some(_), .. }))
            });
            for p in &f.value_parameters {
                if let Some(LocalSymbol::Callable(s)) = self.local_symbol(*p) {
                    let name = self.arena.decls[p.idx()].name;
                    let t = if of_error_call {
                        TypeId::error(ErrorKind::CannotInferValueParameterType { parameter: Some(name), top_level_lambda: false })
                    } else {
                        TypeId::error(ErrorKind::Other(format!("Unknown type for value parameter {}", name.as_str()).into()))
                    };
                    let _ = s.data().return_type.set(t);
                }
            }
            analyzed_any = true;
            let t = self.transform_anonymous_function_body(a.expr, d, None, None);
            if self.ty(a.expr).is_none() {
                let fn_type = super::declarations::construct_function_type(ktrs_sema::standard::FunctionTypeKind::Function, None, &[], t);
                self.set_ty(a.expr, fn_type);
            }
        }
        analyzed_any
    }

    /// The anonymous functions among the arguments of a call (`enterCallArguments`).
    pub fn lambda_arguments_of(&self, id: ExprId) -> Vec<crate::dfa::host::DeclKey> {
        self.raw_arguments_of(id)
            .unwrap_or_default()
            .iter()
            .filter_map(|a| match self.kind(a.expr) {
                ExprKind::AnonymousFunction(d) => Some(self.dkey(*d)),
                _ => None,
            })
            .collect()
    }

    /// `transformCallArguments(expression, data)`.
    pub fn transform_call_arguments(&mut self, id: ExprId, mode: ResolutionMode) {
        let Some(args) = self.raw_arguments_of(id) else { return };
        let mut out = Vec::with_capacity(args.len());
        for a in args {
            if a.kind == ArgumentKind::TrailingLambda {
                self.trailing_lambdas.insert((self.body_id, a.expr));
            }
            let e = self.transform_expr(a.expr, mode.clone());
            out.push(Argument { expr: e, ..a });
        }
        self.set_raw_arguments(id, out);
    }

    fn transform_call_children_context_independent(&mut self, id: ExprId) {
        if self.explicit_receiver_of(id).is_some() {
            let r = self.explicit_receiver_of(id).expect("receiver");
            let r2 = self.transform_expr(r, ResolutionMode::ContextIndependent);
            self.set_explicit_receiver(id, Some(r2));
        }
        self.transform_call_arguments(id, ResolutionMode::ContextIndependent);
    }

    /// `transformTypeArguments`: resolves explicit type arguments of a call/access.
    pub fn transform_type_arguments_of(&mut self, id: ExprId) {
        let args = match self.kind(id) {
            ExprKind::QualifiedAccess { type_arguments, .. } | ExprKind::Call { type_arguments, .. } | ExprKind::CallableReference { type_arguments, .. } => {
                type_arguments.clone()
            }
            _ => return,
        };
        for a in args {
            match a {
                ktrs_sema::hir::TypeProjectionRef::Invariant(t, _) | ktrs_sema::hir::TypeProjectionRef::In(t, _) | ktrs_sema::hir::TypeProjectionRef::Out(t, _) => {
                    let _ = self.resolve_type_ref_in_body(t);
                }
                _ => {}
            }
        }
    }

    /// `transformToIntegerOperatorCallOrApproximateItIfNeeded`.
    fn transform_to_integer_operator_call_or_approximate_it_if_needed(&mut self, id: ExprId, mode: &ResolutionMode) -> ExprId {
        if !matches!(self.kind(id), ExprKind::Call { .. }) {
            return id;
        }
        let Some(receiver) = self.explicit_receiver_of(id) else { return id };
        if !self.is_integer_literal_or_operator_call(receiver) {
            return id;
        }
        // `calleeReference.toResolvedNamedFunctionSymbol()`: also the symbol of a
        // `FirResolvedErrorReference` (`1 plus 1`: INFIX_MODIFIER_REQUIRED).
        let symbol = match self.callee_of(id) {
            Some(Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. }) => *c,
            Some(Reference::ResolvedError(e)) => match e.symbol {
                ResolvedSymbol::Callable(c) => c,
                _ => return id,
            },
            _ => return id,
        };
        let Some(is_unsigned) = crate::body::implicit::wrapped_integer_operator(symbol) else { return id };
        let args = self.raw_arguments_of(id).unwrap_or_default();
        if args.len() > 1 {
            return id;
        }
        let operator_type = integer_literals::create_operator(is_unsigned, false);
        let approximation_is_needed = match mode {
            ResolutionMode::ReceiverResolution { for_callable_reference } => *for_callable_reference,
            ResolutionMode::ContextDependent { .. } => false,
            _ => true,
        };
        self.set_ty(id, operator_type);
        let source = self.e(id).source;
        let marker = self.alloc(source, ExprKind::IntegerLiteralOperatorCall { call: id }, Some(operator_type));
        if approximation_is_needed {
            self.approximate_integer_literal_and_operator(marker, mode.expected_type());
        }
        marker
    }

    /// `isIntegerLiteralOrOperatorCall`.
    pub fn is_integer_literal_or_operator_call(&self, id: ExprId) -> bool {
        match self.kind(id) {
            ExprKind::Literal { kind: LiteralKind::IntegerLiteral | LiteralKind::UnsignedIntegerLiteral, .. } => true,
            ExprKind::IntegerLiteralOperatorCall { .. } => true,
            _ => self.ty(id).is_some_and(|t| matches!(t.kind(), TypeKind::IntegerLiteral { .. })),
        }
    }

    /// `IntegerLiteralAndOperatorApproximationTransformer` on an integer literal or operator
    /// call: replaces integer literal types by the approximated type.
    pub fn approximate_integer_literal_and_operator(&mut self, id: ExprId, expected: Option<TypeId>) {
        let Some(t) = self.ty(id) else { return };
        if !matches!(t.kind(), TypeKind::IntegerLiteral { .. }) {
            return;
        }
        let approximated = integer_literals::get_approximated_type(t, expected);
        self.set_ty(id, approximated);
        match self.kind(id).clone() {
            ExprKind::Literal { .. } => self.replace_literal_kind(id, approximated),
            ExprKind::IntegerLiteralOperatorCall { call } => {
                self.set_ty(call, approximated);
                if let Some(r) = self.explicit_receiver_of(call) {
                    self.approximate_integer_literal_and_operator(r, Some(approximated));
                }
                for a in self.raw_arguments_of(call).unwrap_or_default() {
                    self.approximate_integer_literal_and_operator(a.expr, Some(approximated));
                }
            }
            _ => {}
        }
    }

    /// `transformComponentCall`.
    pub fn transform_component_call(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        // Name-based destructuring of value classes is not enabled by default
        // (`FullValueClasses`/`NameBasedDestructuring` are disabled).
        // `super.transformComponentCall` is `transformFunctionCall`: the data flow of a call
        // (so that a contract of `componentN` applies, e.g. `returns() implies (this != null)`).
        self.transform_annotations_of(id);
        let ExprKind::ComponentCall { receiver, .. } = self.kind(id).clone() else { unreachable!() };
        let cr = self.xref(id);
        self.with_dfa(|d, h| d.enter_call_arguments(h, cr, true, &[]));
        let r = self.transform_as_explicit_receiver(receiver, ResolutionMode::RECEIVER_RESOLUTION, false);
        if let ExprKind::ComponentCall { receiver, .. } = &mut self.e_mut(id).kind {
            *receiver = r;
        }
        self.dfa.exit_call_explicit_receiver();
        self.with_dfa(|d, h| d.exit_call_arguments(h));
        let result = self.resolve_call_and_select_candidate(id, &mode);
        let rr = self.xref(result);
        self.with_dfa(|d, h| d.enter_function_call(h, rr));
        let completed = self.complete_call(result, &mode, false);
        let fr = self.xref(completed);
        let full = mode.force_full_completion();
        self.with_dfa(|d, h| d.exit_function_call(h, fr, true, full));
        self.add_smartcast_if_needed(completed, &mode)
    }

    // ------------------------------------------------------------------ blocks

    /// `transformBlock`.
    pub fn transform_block(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        self.for_block(|this| this.transform_block_in_current_scope(id, mode));
        id
    }

    /// `BodyResolveContext.forBlock`: a new local scope.
    pub fn for_block<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_tower_data_cleanup(|this| {
            this.context.add_local_scope(crate::tower_data::FirLocalScope::new());
            f(this)
        })
    }

    /// `transformBlockInCurrentScope`.
    pub fn transform_block_in_current_scope(&mut self, id: ExprId, mode: ResolutionMode) {
        let br = self.xref(id);
        self.with_dfa(|d, h| d.enter_block(h, br));
        self.transform_annotations_of(id);
        let ExprKind::Block { statements } = self.kind(id).clone() else { unreachable!() };
        let n = statements.len();
        let mut out = Vec::with_capacity(n);
        for (i, s) in statements.into_iter().enumerate() {
            let m = if i + 1 == n {
                match &mode {
                    ResolutionMode::WithExpected(w) => {
                        let mut w = w.clone();
                        w.last_statement_in_block = true;
                        ResolutionMode::WithExpected(w)
                    }
                    other => other.clone(),
                }
            } else {
                ResolutionMode::ContextIndependent
            };
            out.push(self.transform_stmt(s, m));
        }
        let last = out.last().copied();
        if let ExprKind::Block { statements } = &mut self.e_mut(id).kind {
            *statements = out.into();
        }
        match &mode {
            ResolutionMode::WithExpected(w) if self.is_unit_or_flexible_unit(w.expected_type) => {
                // Unit-coercion
                self.set_ty(id, w.expected_type);
                self.unit_coerced_blocks.insert(id);
            }
            _ => {
                // `writeResultType`: the type of the last expression, `Unit` otherwise.
                let t = match last {
                    Some(Stmt::Expr(e)) if self.is_fir_expression(e) => self.resolved_type(e),
                    _ => self.builtin_types().unit,
                };
                self.set_ty(id, t);
            }
        }
        self.with_dfa(|d, h| d.exit_block(h, br));
    }

    /// Whether the node is a `FirExpression` (variable assignments and loops are statements).
    pub fn is_fir_expression(&self, e: ExprId) -> bool {
        !matches!(self.kind(e), ExprKind::Assignment { .. } | ExprKind::While { .. } | ExprKind::DoWhile { .. })
    }

    pub fn is_unit_or_flexible_unit(&self, t: TypeId) -> bool {
        let unit = standard_class_ids().unit;
        let lower = t.lower_bound_if_flexible();
        matches!(lower.kind(), TypeKind::Class { class, nullable: false, .. } if *class == unit)
    }

    // ------------------------------------------------------------------ operators

    /// `transformComparisonExpression`.
    pub fn transform_comparison_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::Comparison { compare_to_call, .. } = self.kind(id).clone() else { unreachable!() };
        let c = self.transform_expr(compare_to_call, ResolutionMode::ContextIndependent);
        if let ExprKind::Comparison { compare_to_call, .. } = &mut self.e_mut(id).kind {
            *compare_to_call = c;
        }
        let t = self.builtin_types().boolean;
        self.set_ty(id, t);
        let cr = self.xref(id);
        self.with_dfa(|d, h| d.exit_comparison_expression_call(h, cr));
        id
    }

    /// `transformEqualityOperatorCall`.
    pub fn transform_equality_operator_call(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::Equality { left, right, op } = self.kind(id).clone() else { unreachable!() };
        self.dfa.enter_equality_operator_call();
        let l = self.transform_expr(left, ResolutionMode::ContextIndependent);
        self.dfa.exit_equality_operator_lhs();
        // `resolutionModeForEqualityOperatorRhs`
        let lhs_type = self.resolved_type(l);
        let rhs_mode = if self.supports(LanguageFeature::ResolveEqualsRhsInDependentContextWithCompletion) {
            ResolutionMode::ContextDependent { hint_for_context_sensitive_resolution: Some(lhs_type) }
        } else {
            let mut m = ResolutionMode::with_expected_type(self.builtin_types().nullable_any);
            if let ResolutionMode::WithExpected(w) = &mut m {
                w.hint_for_context_sensitive_resolution = Some(lhs_type);
            }
            m
        };
        let r = self.transform_expr(right, rhs_mode);
        self.transform_annotations_of(id);
        if let ExprKind::Equality { left, right, .. } = &mut self.e_mut(id).kind {
            *left = l;
            *right = r;
        }
        let t = self.builtin_types().boolean;
        self.set_ty(id, t);
        if self.supports(LanguageFeature::ResolveEqualsRhsInDependentContextWithCompletion) && !self.has_proper_type_for_equality_operator_call_argument(r) {
            self.generate_callee_for_equality_operator_call(id, &mode);
            self.complete_call(id, &mode, false);
        }
        let (er, lr, rr) = (self.xref(id), self.xref(l), self.xref(r));
        let full = mode.force_full_completion();
        self.with_dfa(|d, h| d.exit_equality_operator_call(h, er, op, lr, rr, full));
        id
    }

    fn has_proper_type_for_equality_operator_call_argument(&self, id: ExprId) -> bool {
        let Some(t) = self.ty(id) else { return false };
        !ktrs_sema::typesystem::type_utils::contains(t, &mut |x: TypeId| {
            matches!(x.kind(), TypeKind::TypeVariable { .. } | TypeKind::Error { .. } | TypeKind::IntegerLiteral { .. })
        })
    }

    /// `transformTypeOperatorCall`.
    pub fn transform_type_operator_call(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::TypeOperator { op, argument, type_ref } = self.kind(id).clone() else { unreachable!() };
        let conversion = match op {
            TypeOperator::Is | TypeOperator::NotIs => self.resolve_type_ref_of_is_operator(type_ref),
            _ => self.resolve_type_ref_in_body_with_bare_types(type_ref),
        };
        // `transformTypeOperatorCallChildren`.
        let arg_mode = match op {
            TypeOperator::As | TypeOperator::SafeAs => {
                let is_call = match self.kind(argument) {
                    ExprKind::Call { .. } => true,
                    ExprKind::SafeCall { selector, .. } => matches!(self.kind(*selector), ExprKind::Call { .. }),
                    _ => false,
                };
                let expected = conversion.filter(|t| {
                    !matches!(t.kind(), TypeKind::Class { .. })
                        || !t.type_arguments().is_empty()
                        || t.class_id().and_then(|c| self.r.class_like(self.session, c)).is_some_and(|s| s.data().type_parameters.is_empty())
                });
                match (is_call, expected) {
                    (true, Some(t)) => {
                        let t = if op == TypeOperator::SafeAs { self.ctx.with_nullability(t, true) } else { t };
                        let mut w = super::mode::WithExpectedType {
                            expected_type: t,
                            expected_type_source: self.arena.type_ref(type_ref).source,
                            last_statement_in_block: false,
                            from_cast: true,
                            array_literal_position: None,
                            hint_for_context_sensitive_resolution: None,
                            force_full_completion: true,
                        };
                        w.from_cast = true;
                        ResolutionMode::WithExpected(w)
                    }
                    _ => ResolutionMode::ContextIndependent,
                }
            }
            _ => ResolutionMode::ContextIndependent,
        };
        self.transform_annotations_of(id);
        let a = self.transform_expr(argument, arg_mode);
        if let ExprKind::TypeOperator { argument, .. } = &mut self.e_mut(id).kind {
            *argument = a;
        }
        let conversion = match conversion {
            Some(t) => self.with_type_arguments_for_bare_type(t, a, type_ref),
            None => TypeId::error(ErrorKind::Other("no conversion type".into())),
        };
        self.arena.type_refs[type_ref.idx()].ty = Some(conversion);
        let t = match op {
            TypeOperator::Is | TypeOperator::NotIs => self.builtin_types().boolean,
            TypeOperator::As => conversion,
            TypeOperator::SafeAs => self.ctx.with_nullability(conversion, true),
        };
        self.set_ty(id, t);
        let (tr, ar) = (self.xref(id), self.xref(a));
        self.with_dfa(|d, h| d.exit_type_operator_call(h, tr, op, ar, conversion));
        id
    }

    /// `FirDiagnosticRenderers.STAR_PROJECTED_CLASS`: the relative class name with a star for
    /// each type parameter after the class that declares it (`Outer<*>.Inner`).
    fn render_star_projected_class(&self, class: ktrs_sema::symbols::ClassSymbol) -> String {
        let mut chain = vec![class];
        while let Some(outer) = chain.last().and_then(|c| c.class_id().outer()).and_then(|o| self.r.class_like(self.session, o)) {
            chain.push(outer);
        }
        let mut out = String::new();
        for c in chain.iter().rev() {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(c.class_id().short_name().as_str());
            let own = self.r.own_type_parameter_count(*c);
            if own > 0 {
                out.push('<');
                out.push_str(&vec!["*"; own].join(", "));
                out.push('>');
            }
        }
        out
    }

    /// `withTypeArgumentsForBareType`.
    fn with_type_arguments_for_bare_type(&mut self, t: TypeId, argument: ExprId, type_ref: ktrs_sema::hir::TypeRefId) -> TypeId {
        let expanded = self.fully_expanded_type(t);
        if !matches!(expanded.kind(), TypeKind::Class { .. }) || !expanded.type_arguments().is_empty() {
            return t;
        }
        let Some(class) = expanded.class_id().and_then(|c| self.r.class_like(self.session, c)) else { return t };
        // Local inner classes do not list the type parameters they capture from their outer
        // classes here; upstream they do, and a bare type cannot infer them.
        if class.data().type_parameters.is_empty() {
            let mut captured = 0;
            let mut inner = class;
            while self.r.is_inner(inner) {
                let Some(outer) = inner.class_id().outer().and_then(|o| self.r.class_like(self.session, o)) else { break };
                captured += self.r.own_type_parameter_count(outer);
                inner = outer;
            }
            if captured == 0 || !class.class_id().is_local() {
                return t;
            }
            // The arguments come from a left operand of (a subclass of) the class itself.
            let mut original_classes = Vec::new();
            let original = self.resolved_type(self.unwrap_expression(argument));
            self.collect_symbols_for_type(original, &mut original_classes);
            if original.is_error() || original_classes.iter().any(|c| self.is_subclass_of(*c, class)) {
                return t;
            }
            let d = ConeDiagnostic::NoTypeArgumentsOnRhs { expected: captured, star_projected_class: self.render_star_projected_class(class).into() };
            let t = self.error_type(&d);
            let d = self.cone(d);
            self.body_type_ref_errors.push((type_ref, d));
            return t;
        }
        let original = self.resolved_type(self.unwrap_expression(argument));
        // `inferenceSession.getAndSemiFixCurrentResultIfTypeVariable(originalType) ?: originalType`
        let original = match &self.inference_session {
            Some(crate::calls::completion::InferenceSession::Pcla(pcla)) => pcla.get_and_semi_fix_current_result_if_type_variable(original).unwrap_or(original),
            _ => original,
        };
        match crate::body::implicit::compute_representative_type_for_bare_type(self, expanded, original) {
            Some(n) if n.type_arguments().is_empty() => t,
            Some(n) => n,
            None => {
                // A local class whose type parameters are all captured from enclosing functions
                // (not its own nor those of its outer classes) gets its default type.
                let mut outer_classes = vec![class];
                let mut next = class.class_id().outer().filter(|o| o.is_local());
                while let Some(o) = next.and_then(|o| self.r.class_like(self.session, o)) {
                    outer_classes.push(o);
                    next = o.class_id().outer().filter(|o| o.is_local());
                }
                let captures_only_function_parameters = class.data().type_parameters.iter().all(|p| match p.data().owner.get() {
                    Some(ktrs_sema::symbols::TypeParamOwner::Class(c)) => !outer_classes.contains(c),
                    _ => true,
                });
                let local = matches!(class.data().origin, ktrs_sema::symbols::Origin::Local { .. });
                if local && captures_only_function_parameters {
                    crate::member_scopes::default_type(class)
                } else {
                    let d = ConeDiagnostic::NoTypeArgumentsOnRhs { expected: class.data().type_parameters.len(), star_projected_class: self.render_star_projected_class(class).into() };
                    let t = self.error_type(&d);
                    let d = self.cone(d);
                    self.body_type_ref_errors.push((type_ref, d));
                    t
                }
            }
        }
    }

    /// `transformCheckNotNullCall`.
    pub fn transform_check_not_null_call(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if self.has_resolved_type(id) {
            return id;
        }
        self.dfa.enter_check_not_null_call();
        self.transform_annotations_of(id);
        let ExprKind::CheckNotNull { argument } = self.kind(id).clone() else { unreachable!() };
        let a = self.transform_expr(argument, ResolutionMode::CONTEXT_DEPENDENT);
        if let ExprKind::CheckNotNull { argument } = &mut self.e_mut(id).kind {
            *argument = a;
        }
        self.generate_callee_for_check_not_null_call(id, &mode);
        self.complete_call(id, &mode, false);
        if mode.force_full_completion() {
            self.analyze_remaining_lambda_arguments(id);
        }
        let (cr, ar) = (self.xref(id), self.xref(a));
        let full = mode.force_full_completion();
        self.with_dfa(|d, h| d.exit_check_not_null_call(h, cr, ar, full));
        id
    }

    /// `transformBooleanOperatorExpression`.
    pub fn transform_boolean_operator_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let boolean = self.builtin_types().boolean;
        let ExprKind::BooleanOperator { left, right, is_and } = self.kind(id).clone() else { unreachable!() };
        let br = self.xref(id);
        self.with_dfa(|d, h| d.enter_boolean_operator_expression(h, br, is_and));
        let l = self.transform_expr(left, ResolutionMode::with_expected_type(boolean));
        let (lr, lv) = (self.xref(l), self.boolean_literal_value(l));
        self.with_dfa(|d, h| d.exit_left_boolean_operator_expression_argument(h, br, is_and, lr, lv));
        let r = self.transform_expr(right, ResolutionMode::with_expected_type(boolean));
        let (rr, rv) = (self.xref(r), self.boolean_literal_value(r));
        self.with_dfa(|d, h| d.exit_boolean_operator_expression(h, br, is_and, lr, rr, lv, rv));
        if let ExprKind::BooleanOperator { left, right, .. } = &mut self.e_mut(id).kind {
            *left = l;
            *right = r;
        }
        self.transform_annotations_of(id);
        self.set_ty(id, boolean);
        id
    }

    /// `booleanLiteralValue` of an operand.
    pub fn boolean_literal_value(&self, e: ExprId) -> Option<bool> {
        match self.kind(e) {
            ExprKind::Literal { value: LiteralValue::Bool(b), .. } => Some(*b),
            _ => None,
        }
    }

    /// `transformVariableAssignment`.
    pub fn transform_variable_assignment(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::Assignment { lvalue, rvalue } = self.kind(id).clone() else { unreachable!() };
        let l = self.transform_lvalue(lvalue);
        let expected = self.resolved_type(l);
        let old_rhs = std::mem::replace(&mut self.context.is_inside_assignment_rhs, true);
        let r = self.transform_expr(rvalue, ResolutionMode::with_expected_type(expected));
        self.context.is_inside_assignment_rhs = old_rhs;
        if let ExprKind::Assignment { lvalue, rvalue } = &mut self.e_mut(id).kind {
            *lvalue = l;
            *rvalue = r;
        }
        // `inferenceSession.addSubtypeConstraintIfCompatible(rValue.resolvedType, lValue.resolvedType, variableAssignment)`
        if let Some(crate::calls::completion::InferenceSession::Pcla(pcla)) = &self.inference_session {
            pcla.add_subtype_constraint_if_compatible(self.resolved_type(r), self.resolved_type(l));
        }
        let property = self.variable_symbol_of(self.unwrap_expression(l)).map(crate::dfa::host::DfaSymbol::Callable);
        let (ar, lr, rr) = (self.xref(id), self.xref(l), self.xref(r));
        self.with_dfa(|d, h| d.exit_variable_assignment(h, ar, lr, rr, property));
        id
    }

    /// `transformLValue(transformer, ResolutionMode.AssignmentLValue(variableAssignment))`.
    fn transform_lvalue(&mut self, lvalue: ExprId) -> ExprId {
        match self.kind(lvalue) {
            ExprKind::DesugaredAssignmentValueReference { .. } => self.transform_desugared_assignment_value_reference(lvalue, ResolutionMode::AssignmentLValue),
            _ => self.transform_expr(lvalue, ResolutionMode::AssignmentLValue),
        }
    }

    /// `FirDesugaredAssignmentValueReferenceExpression`: the type of the referenced expression.
    pub fn transform_desugared_assignment_value_reference(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::DesugaredAssignmentValueReference { expression } = self.kind(id).clone() else { unreachable!() };
        if !self.has_resolved_type(expression) {
            let e = self.transform_expr(expression, ResolutionMode::ContextIndependent);
            if let ExprKind::DesugaredAssignmentValueReference { expression } = &mut self.e_mut(id).kind {
                *expression = e;
            }
        }
        let ExprKind::DesugaredAssignmentValueReference { expression } = self.kind(id).clone() else { unreachable!() };
        let t = self.resolved_type(expression);
        self.set_ty(id, t);
        id
    }

    /// `transformCallableReferenceAccess`.
    pub fn transform_callable_reference_access(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if matches!(self.callee_of(id), Some(Reference::ResolvedNamed { .. })) {
            return id;
        }
        if let Some(Reference::Resolved { name, target, source }) = self.callee_of(id).cloned() {
            return self.transform_property_reference_of_delegate_accessor(id, name, target, source);
        }
        self.transform_annotations_of(id);
        let ExprKind::CallableReference { explicit_receiver, error_arguments, has_question_mark_at_lhs, .. } = self.kind(id).clone() else { unreachable!() };
        if let Some(args) = error_arguments {
            let out: Vec<ExprId> = args.into_iter().map(|a| self.transform_expr(a, ResolutionMode::ContextIndependent)).collect();
            if let ExprKind::CallableReference { error_arguments, .. } = &mut self.e_mut(id).kind {
                *error_arguments = Some(out.into());
            }
        }
        if let Some(r) = explicit_receiver {
            let lhs = self.transform_as_explicit_receiver(r, ResolutionMode::ReceiverResolution { for_callable_reference: true }, false);
            if has_question_mark_at_lhs {
                if let ExprKind::ResolvedQualifier(q) = &mut self.e_mut(lhs).kind {
                    q.is_nullable_lhs_for_callable_reference = true;
                }
            }
            self.set_explicit_receiver(id, Some(lhs));
        }
        let result = if mode.is_context_dependent() {
            // `storeCallableReferenceContext`
            let snapshot = self.context.tower_data_context().create_snapshot(false);
            let key = self.xref(id);
            self.context.callable_reference_contexts.insert(key, snapshot);
            id
        } else {
            self.resolve_callable_reference_with_synthetic_outer_call(id, mode.expected_type())
        };
        let cr = self.xref(result);
        self.with_dfa(|d, h| d.exit_callable_reference(h, cr));
        result
    }

    /// The `::property` argument of the `getValue`/`setValue`/`provideDelegate` calls of
    /// delegated property accessors (created resolved by the raw builder): its type is the
    /// `KPropertyN` type of the property (`replacePropertyReferenceTypeInDelegateAccessors`), with
    /// a star projection while the property type is not known yet.
    fn transform_property_reference_of_delegate_accessor(&mut self, id: ExprId, name: Name, target: ktrs_sema::hir::DeclRef, source: Source) -> ExprId {
        let Some(LocalSymbol::Callable(p)) = self.decl_ref_symbol(target) else { return id };
        self.set_callee(id, Reference::ResolvedNamed { name, symbol: ResolvedSymbol::Callable(p), kind: ResolvedReferenceKind::Callable, source });
        let ids = standard_class_ids();
        let property_type = match p.data().return_type.get() {
            Some(t) => Projection::Invariant(*t),
            None => Projection::Star,
        };
        let is_var = self.is_var(p);
        let receiver = self.signature_of(p).and_then(|s| s.receiver).or_else(|| {
            p.data().dispatch_class.and_then(|c| self.r.class_like(self.session, c)).map(|c| {
                let n = c.data().type_parameters.len();
                TypeId::class(c.class_id(), (0..n).map(|_| Projection::Star).collect::<Args>(), false)
            })
        });
        let t = match (receiver, is_var) {
            (Some(r), false) => TypeId::class(ids.kproperty1, smallvec::smallvec![Projection::Invariant(r), property_type], false),
            (Some(r), true) => TypeId::class(ids.kmutable_property1, smallvec::smallvec![Projection::Invariant(r), property_type], false),
            (None, false) => TypeId::class(ids.kproperty0, smallvec::smallvec![property_type], false),
            (None, true) => TypeId::class(ids.kmutable_property0, smallvec::smallvec![property_type], false),
        };
        self.set_ty(id, t);
        id
    }

    /// `transformGetClassCall`.
    pub fn transform_get_class_call(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::GetClass { argument } = self.kind(id).clone() else { unreachable!() };
        let data_for_lhs = match self.kind(argument) {
            ExprKind::Literal { kind, .. } => ResolutionMode::with_expected_type(self.literal_kind_type(*kind)),
            _ => ResolutionMode::ContextIndependent,
        };
        let lhs = self.transform_as_explicit_receiver(argument, data_for_lhs, true);
        if let ExprKind::GetClass { argument } = &mut self.e_mut(id).kind {
            *argument = lhs;
        }
        let type_of_expression = match self.kind(lhs).clone() {
            ExprKind::ResolvedQualifier(q) => {
                let r = self.xref(lhs);
                crate::calls::ResolutionHost::mark_qualifier_not_used_as_expression(self, r);
                // `lhs.typeArguments`: the arguments written on the qualifier. The qualifier carries
                // the resolved ones unless one of them is a star or placeholder projection
                // (`qualifier_type_arguments`); then the written ones are read.
                let written_type = |t: ktrs_sema::hir::TypeRefId| self.arena.type_ref(t).ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other("type argument".into())));
                let written = || -> Args {
                    q.type_argument_refs
                        .iter()
                        .map(|a| match *a {
                            ktrs_sema::hir::TypeProjectionRef::Invariant(t, _) => Projection::Invariant(written_type(t)),
                            ktrs_sema::hir::TypeProjectionRef::In(t, _) => Projection::In(written_type(t)),
                            ktrs_sema::hir::TypeProjectionRef::Out(t, _) => Projection::Out(written_type(t)),
                            ktrs_sema::hir::TypeProjectionRef::Star(_) | ktrs_sema::hir::TypeProjectionRef::Placeholder(_) => Projection::Star,
                        })
                        .collect()
                };
                let args: Args = if !q.type_arguments.is_empty() {
                    q.type_arguments.iter().copied().collect()
                } else if !q.type_argument_refs.is_empty() {
                    written()
                } else {
                    let n = q.symbol.map(|s| s.data().type_parameters.len()).unwrap_or(0);
                    (0..n).map(|_| Projection::Star).collect()
                };
                match q.symbol {
                    Some(s) => {
                        let t = TypeId::class(s.class_id(), args, false);
                        self.set_ty(lhs, t);
                        Projection::Invariant(t)
                    }
                    None => Projection::Invariant(self.resolved_type(lhs)),
                }
            }
            ExprKind::ResolvedReifiedParameterReference { param } => {
                Projection::Invariant(TypeId::type_parameter(param, false))
            }
            _ => {
                let t = self.resolved_type(lhs);
                if t.is_error() {
                    Projection::Invariant(t)
                } else {
                    Projection::Out(t)
                }
            }
        };
        let t = TypeId::class(standard_class_ids().kclass, smallvec::smallvec![type_of_expression], false);
        self.set_ty(id, t);
        let gr = self.xref(id);
        self.with_dfa(|d, h| d.exit_get_class_call(h, gr));
        id
    }

    /// `transformAnnotationCall`.
    pub fn transform_annotation_call(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::AnnotationCall { type_ref, resolved, error, .. } = self.kind(id).clone() else { unreachable!() };
        if resolved.is_some() {
            return id;
        }
        let ty = self.resolve_type_ref_in_body(type_ref).unwrap_or_else(|| TypeId::error(ErrorKind::Other("annotation type".into())));
        self.set_ty(id, ty);
        if error.is_some() {
            return id;
        }
        let old = std::mem::replace(&mut self.context.is_inside_annotation_context, true);
        let r = self.resolve_and_complete_annotation_call(id, ty);
        self.context.is_inside_annotation_context = old;
        r
    }

    /// `transformDelegatedConstructorCall`.
    pub fn transform_delegated_constructor_call(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        if self.implicit_type_only {
            return id;
        }
        if matches!(self.callee_of(id), Some(Reference::ResolvedNamed { .. } | Reference::ConeError { .. } | Reference::ResolvedError(_))) {
            return id;
        }
        self.resolve_delegated_constructor_call(id)
    }

    /// `transformMultiDelegatedConstructorCall`.
    pub fn transform_multi_delegated_constructor_call(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::MultiDelegatedConstructorCall { calls } = self.kind(id).clone() else { unreachable!() };
        let out: Vec<ExprId> = calls.into_iter().map(|c| self.transform_expr(c, mode.clone())).collect();
        if let ExprKind::MultiDelegatedConstructorCall { calls } = &mut self.e_mut(id).kind {
            *calls = out;
        }
        id
    }

    /// `useArrayLiteralResolution()`.
    pub fn use_array_literal_resolution(&self) -> bool {
        let language = self.r.language(self.session);
        !language.supports(ktrs_sema::typesystem::LanguageFeature::CollectionLiterals)
            && !crate::checkers::features::supports(language, crate::checkers::features::CollectionLiteralsBasedAnnotationResolution)
    }

    /// `transformCollectionLiteralInAnnotation`, `forCollectionLiteralInAnnotationResolution`
    /// branch (the default value of an annotation constructor parameter or an argument of an
    /// annotation call): the elements are resolved with the element type of the expected array
    /// type, then the literal as a call of the `arrayOf` function of the expected type whose
    /// arguments they are.
    fn transform_collection_literal_in_annotation(&mut self, id: ExprId, elements: &[ExprId], expected: TypeId, mode: ResolutionMode) -> ExprId {
        let element_mode = match crate::body::implicit::array_element_type(self, expected) {
            Some(e) => ResolutionMode::with_expected_type(e),
            None => ResolutionMode::CONTEXT_DEPENDENT,
        };
        let out: Vec<ExprId> = elements.iter().map(|e| self.transform_expr(*e, element_mode.clone())).collect();
        if let ExprKind::CollectionLiteral { elements } = &mut self.e_mut(id).kind {
            *elements = out.clone().into();
        }
        self.generate_synthetic_array_of_call(id, &out, expected, &mode);
        self.complete_call(id, &mode, false)
    }

    /// `transformCollectionLiteral` (collection literals are only allowed in annotations: the
    /// array literal is resolved as `arrayOf(...)` of the expected array type).
    pub fn transform_collection_literal(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::CollectionLiteral { elements } = self.kind(id).clone() else { unreachable!() };
        let expected = mode.expected_type();
        if let (ResolutionMode::WithExpected(w), Some(expected)) = (&mode, expected) {
            // `useArrayLiteralResolution()`; the collection literal resolution of the two features
            // is not ported (approximated below).
            if w.array_literal_position.is_some() && self.use_array_literal_resolution() {
                return self.transform_collection_literal_in_annotation(id, &elements, expected, mode);
            }
        }
        let element_mode = match expected.and_then(|t| crate::body::implicit::array_element_type(self, t)) {
            Some(e) => ResolutionMode::with_expected_type(e),
            None => ResolutionMode::CONTEXT_DEPENDENT,
        };
        // With an expected element type (`transformCollectionLiteralInAnnotation`:
        // `transformChildren(withExpectedType(elementType))`) the elements are resolved on their
        // own, lambdas included: no call-arguments bracket, nothing is postponed. In dependent
        // mode they are resolved like the arguments of a call
        // (`enterCallArguments(collectionLiteral)`) and completed with the collection literal (it
        // is not resolved as an `arrayOf` call).
        let dependent = matches!(element_mode, ResolutionMode::ContextDependent { .. });
        let cr = self.xref(id);
        if dependent {
            let lambdas: Vec<crate::dfa::host::DeclKey> = elements
                .iter()
                .filter_map(|e| match self.kind(*e) {
                    ExprKind::AnonymousFunction(d) => Some(self.dkey(*d)),
                    _ => None,
                })
                .collect();
            self.with_dfa(|d, h| d.enter_call_arguments(h, cr, true, &lambdas));
        }
        let out: Vec<ExprId> = elements.iter().map(|e| self.transform_expr(*e, element_mode.clone())).collect();
        if dependent {
            self.with_dfa(|d, h| d.exit_call_arguments(h));
            self.with_dfa(|d, h| d.enter_function_call(h, cr));
        }
        for &e in &out {
            let e = self.complete_call(e, &ResolutionMode::ContextIndependent, false);
            self.analyze_remaining_lambda_arguments(e);
        }
        if dependent {
            self.with_dfa(|d, h| d.exit_function_call(h, cr, true, true));
        }
        if let ExprKind::CollectionLiteral { elements } = &mut self.e_mut(id).kind {
            *elements = out.clone().into();
        }
        let t = match expected {
            Some(t) if crate::body::implicit::array_element_type(self, t).is_some() => t,
            _ => {
                for &e in &out {
                    self.approximate_integer_literal_and_operator(e, None);
                }
                let types: Vec<TypeId> = out.iter().map(|e| self.resolved_type(*e)).collect();
                let improper = |t: &TypeId| {
                    ktrs_sema::typesystem::type_utils::contains(*t, &mut |x| x.is_error() || matches!(x.kind(), TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } | TypeKind::IntegerLiteral { .. }))
                };
                let element = if types.is_empty() {
                    self.builtin_types().any
                } else if types.iter().any(improper) {
                    TypeId::error(ErrorKind::Other("collection literal element".into()))
                } else {
                    ktrs_sema::typesystem::common_supertype::common_super_type(self.ctx, &types)
                };
                TypeId::class(standard_class_ids().array, smallvec::smallvec![Projection::Invariant(element)], false)
            }
        };
        self.set_ty(id, t);
        id
    }

    /// `transformWrappedDelegateExpression` outside a property (resolves the expression).
    pub fn transform_wrapped_delegate_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::WrappedDelegate { expression, .. } = self.kind(id).clone() else { unreachable!() };
        let e = self.transform_expr(expression, mode);
        if let ExprKind::WrappedDelegate { expression, .. } = &mut self.e_mut(id).kind {
            *expression = e;
        }
        let t = self.resolved_type(e);
        self.set_ty(id, t);
        id
    }

    /// `transformAnonymousObjectExpression`.
    pub fn transform_anonymous_object_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let ExprKind::AnonymousObject(decl) = self.kind(id).clone() else { unreachable!() };
        // `anonymousObject.transformAnnotations`.
        self.transform_annotations_of(id);
        let class = self.transform_anonymous_object(decl, mode);
        if !self.has_resolved_type(id) {
            self.set_ty(id, crate::member_scopes::default_type(class));
        }
        let (er, dk) = (self.xref(id), self.dkey(decl));
        self.with_dfa(|d, h| d.exit_anonymous_object_expression(h, er, dk));
        id
    }

    /// `transformSafeCallExpression`.
    pub fn transform_safe_call_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        let old = self.containing_safe_call_expression.replace(id);
        self.transform_annotations_of(id);
        let ExprKind::SafeCall { receiver, subject, selector, kind } = self.kind(id).clone() else { unreachable!() };
        let r = self.transform_expr(receiver, ResolutionMode::RECEIVER_RESOLUTION);
        self.approximate_integer_literal_and_operator(r, None);
        if let ExprKind::SafeCall { receiver, .. } = &mut self.e_mut(id).kind {
            *receiver = r;
        }
        // `checkedSubjectRef.value.propagateTypeFromOriginalReceiver(receiver)`
        if let ExprKind::CheckedSafeCallSubject { original_receiver } = &mut self.e_mut(subject).kind {
            *original_receiver = r;
        }
        let (sr, rr) = (self.xref(id), self.xref(r));
        self.with_dfa(|d, h| d.enter_safe_call_after_null_check(h, sr, rr, kind));
        // K2's propagateTypeFromOriginalReceiver keeps member resolution on the
        // type before a stable smart cast intersected it with Nothing?. Otherwise
        // bottom is compatible with unrelated extension receivers as well.
        let receiver_type = match self.kind(r) {
            ExprKind::SmartCast {
                smartcast_type_without_nullable_nothing: Some(t),
                stability: ktrs_sema::hir::SmartcastStability::StableValue,
                ..
            } => *t,
            _ => self.resolved_type(r),
        };
        let receiver_type = self.ctx.fully_expanded_type(receiver_type);
        let subject_type = self.ctx.make_definitely_not_null_or_not_null(receiver_type, false);
        self.set_ty(subject, subject_type);
        let s = self.transform_expr(selector, mode);
        if let ExprKind::SafeCall { selector, .. } = &mut self.e_mut(id).kind {
            *selector = s;
        }
        self.propagate_type_from_qualified_access_after_null_check(id);
        self.with_dfa(|d, h| d.exit_safe_call(h, sr, kind));
        self.containing_safe_call_expression = old;
        id
    }

    /// `propagateTypeFromQualifiedAccessAfterNullCheck`: the type of a safe call from its selector.
    pub fn propagate_type_from_qualified_access_after_null_check(&mut self, id: ExprId) {
        let ExprKind::SafeCall { selector: s, .. } = *self.kind(id) else { unreachable!() };
        let t = match self.ty(s) {
            Some(_) if self.is_statement_like_selector(s) => self.builtin_types().unit,
            Some(t) => self.ctx.with_nullability(t, true),
            None => self.builtin_types().unit,
        };
        self.set_ty(id, t);
    }

    /// Whether the selector of a safe call is a statement (`a?.b = c`): the safe call then has
    /// type `Unit`.
    fn is_statement_like_selector(&self, s: ExprId) -> bool {
        matches!(self.kind(s), ExprKind::Assignment { .. })
    }

    // ------------------------------------------------------------------ desugared operators

    /// `transformAugmentedAssignment`.
    pub fn transform_augmented_assignment(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::AugmentedAssignment { op, lhs, rhs } = self.kind(id).clone() else { unreachable!() };
        let source = self.e(id).source;
        let fake = source.with_kind(augmented_source_kind(op));
        // `enterCallArguments(augmentedAssignment, listOf(rightArgument))`
        let lambdas: Vec<crate::dfa::host::DeclKey> = match self.kind(rhs) {
            ExprKind::AnonymousFunction(d) => vec![self.dkey(*d)],
            _ => Vec::new(),
        };
        let ar = self.xref(id);
        self.with_dfa(|d, h| d.enter_call_arguments(h, ar, false, &lambdas));
        let left = self.transform_as_explicit_receiver(lhs, ResolutionMode::RECEIVER_RESOLUTION, false);
        let right = self.transform_expr(rhs, ResolutionMode::CONTEXT_DEPENDENT);
        self.with_dfa(|d, h| d.exit_call_arguments(h));
        let reference_source = self.operation_reference_source(id);
        // x.plusAssign(y)
        let assign_name = assign_operator_name(op);
        let assign_call = self.build_operator_call(assign_name, fake, reference_source, left, vec![right]);
        self.copy_expr_annotations(id, assign_call);
        let resolved_assign = self.transform_function_call_internal(assign_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        let assign_ok = self.candidate_is_successful(resolved_assign);
        // x = x + y
        let simple_name = simple_operator_name(op);
        let simple_call = self.build_operator_call(simple_name, fake, reference_source, left, vec![right]);
        self.copy_expr_annotations(id, simple_call);
        let resolved_operator = self.transform_function_call_internal(simple_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        let operator_ok = self.candidate_is_successful(resolved_operator);
        let operator_return_type_matches = operator_ok == Some(true) && self.candidate_return_type_is_subtype_of(resolved_operator, self.resolved_type(left));
        let lhs_variable = self.variable_symbol_of(left);
        let lhs_is_var = lhs_variable.is_some_and(|v| self.is_var(v));
        let assign_ok = assign_ok == Some(true);
        let operator_ok = operator_ok == Some(true);
        let choose_assign = |this: &mut Self| {
            let r = this.xref(resolved_assign);
            this.with_dfa(|d, h| d.enter_function_call(h, r));
            let completed = this.complete_call(resolved_assign, &ResolutionMode::ContextIndependent, false);
            this.analyze_remaining_lambda_arguments(completed);
            this.with_dfa(|d, h| d.exit_function_call(h, r, true, true));
            completed
        };
        if assign_ok && !lhs_is_var {
            return choose_assign(self);
        }
        if !assign_ok && !operator_ok {
            let assign_resolved = !self.candidate_is_unresolved_name(resolved_assign);
            let operator_resolved = !self.candidate_is_unresolved_name(resolved_operator);
            return if assign_resolved {
                choose_assign(self)
            } else if operator_resolved {
                self.choose_operator(id, resolved_operator, left, lhs_variable, source, op)
            } else {
                choose_assign(self)
            };
        }
        if !assign_ok && operator_ok {
            return self.choose_operator(id, resolved_operator, left, lhs_variable, source, op);
        }
        if assign_ok && !operator_ok {
            return choose_assign(self);
        }
        if matches!(self.resolved_type(left).kind(), TypeKind::Dynamic { .. }) || !operator_return_type_matches {
            return choose_assign(self);
        }
        // `reportAmbiguity`
        let r = choose_assign(self);
        self.report_operator_ambiguity(r, source, resolved_operator);
        r
    }

    /// `chooseOperator` of `transformAugmentedAssignment`.
    fn choose_operator(&mut self, id: ExprId, resolved_operator: ExprId, left: ExprId, lhs_variable: Option<CallableSymbol>, source: Source, op: AugmentedOperator) -> ExprId {
        let mode = match lhs_variable {
            Some(v) => ResolutionMode::with_expected_type(self.return_type_of(v)),
            None => ResolutionMode::ContextIndependent,
        };
        let r = self.xref(resolved_operator);
        self.with_dfa(|d, h| d.enter_function_call(h, r));
        let completed = self.complete_call(resolved_operator, &mode, false);
        self.analyze_remaining_lambda_arguments(completed);
        self.with_dfa(|d, h| d.exit_function_call(h, r, true, true));
        let kind = augmented_source_kind(op);
        let unwrapped_left = self.unwrap_smartcast_expression(left);
        let left_source = self.e(left).source;
        let lv_source = if left_source.node.is_none() { source.with_kind(Desugaring::DesugaredAssignmentLValueSourceIsNull) } else { left_source.with_kind(kind) };
        let lvalue = self.alloc(lv_source, ExprKind::DesugaredAssignmentValueReference { expression: unwrapped_left }, None);
        let assignment = self.alloc(source.with_kind(kind), ExprKind::Assignment { lvalue, rvalue: completed }, None);
        self.copy_expr_annotations(id, assignment);
        let stmt = match self.generate_explicit_receiver_temporary_variable(unwrapped_left, left_source.with_kind(kind)) {
            Some(tmp) => {
                let block = self.alloc(source.with_kind(kind), ExprKind::Block { statements: vec![Stmt::Decl(tmp), Stmt::Expr(assignment)].into() }, None);
                self.copy_expr_annotations(id, block);
                block
            }
            None => assignment,
        };
        self.transform_expr(stmt, ResolutionMode::ContextIndependent)
    }

    /// `annotations += from.annotations` on a node built from `from`.
    fn copy_expr_annotations(&mut self, from: ExprId, to: ExprId) {
        if let Some(a) = self.arena.expr_annotations.get(&from).cloned() {
            self.arena.expr_annotations.insert(to, a);
        }
    }

    /// `GeneratorOfPlusAssignCalls.createFunctionCall` (the caller copies the annotations).
    fn build_operator_call(&mut self, name: Name, source: Source, reference_source: Source, receiver: ExprId, arguments: Vec<ExprId>) -> ExprId {
        let callee = Reference::Named { name, source: if reference_source.node.is_none() { source } else { reference_source } };
        let arguments = arguments.into_iter().map(|e| Argument { source: self.e(e).source, kind: ArgumentKind::Positional, expr: e }).collect();
        self.alloc(
            source,
            ExprKind::Call {
                callee,
                explicit_receiver: Some(receiver),
                type_arguments: Vec::new().into(),
                arguments,
                origin: CallOrigin::Operator,
                is_implicit_invoke: false,
                is_call_with_explicit_receiver: false,
                resolved: None,
            },
            None,
        )
    }

    /// The source of the operation reference of an augmented assignment (`toReference(session)?.source`).
    fn operation_reference_source(&self, _id: ExprId) -> Source {
        Source::NONE
    }

    /// `transformIncrementDecrementExpression`.
    pub fn transform_increment_decrement_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::IncrementDecrement { is_prefix, operation_name, expression, operation_source } = self.kind(id).clone() else { unreachable!() };
        let is_inc = operation_name.as_str() == "inc";
        let kind = |element| Desugaring::DesugaredIncrementOrDecrement { is_prefix, is_inc, element };
        self.transform_annotations_of(id);
        let expression = self.transform_expr(expression, ResolutionMode::ContextIndependent);
        if matches!(self.kind(expression), ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. }) {
            let s = self.e(expression).source;
            self.e_mut(expression).source = s.with_kind(kind(IncDecElement::PrimaryReceiver));
        }
        let source = self.e(id).source;
        let desugared_source = source.with_kind(kind(IncDecElement::DesugaredExpression));
        let receiver_variable_source = source.with_kind(kind(IncDecElement::ReceiverVariable));
        let unary_variable_source = source.with_kind(kind(IncDecElement::UnaryVariable));
        let lvalue_source = {
            let inner = match self.kind(expression) {
                ExprKind::Error { expression: Some(e), .. } => *e,
                _ => expression,
            };
            let s = self.e(inner).source;
            if s.node.is_none() { desugared_source.with_kind(Desugaring::DesugaredAssignmentLValueSourceIsNull) } else { s.with_kind(kind(IncDecElement::DesugaredExpression)) }
        };
        let mut statements = Vec::new();
        if let Some(tmp) = self.generate_explicit_receiver_temporary_variable(expression, receiver_variable_source) {
            statements.push(Stmt::Decl(tmp));
        }
        let unwrapped = self.unwrap_smartcast_expression(expression);
        let build_call = |this: &mut Self, receiver: ExprId| -> ExprId {
            let callee = Reference::Named { name: operation_name, source: operation_source.with_kind(kind(IncDecElement::DesugaredExpression)) };
            let call = this.alloc(
                operation_source,
                ExprKind::Call {
                    callee,
                    explicit_receiver: Some(receiver),
                    type_arguments: Vec::new().into(),
                    arguments: Vec::new().into(),
                    origin: CallOrigin::Operator,
                    is_implicit_invoke: false,
                    is_call_with_explicit_receiver: false,
                    resolved: None,
                },
                None,
            );
            this.transform_expr(call, ResolutionMode::ContextIndependent)
        };
        let build_assignment = |this: &mut Self, rvalue: ExprId| -> ExprId {
            let lvalue = this.alloc(lvalue_source, ExprKind::DesugaredAssignmentValueReference { expression: unwrapped }, None);
            let a = this.alloc(desugared_source, ExprKind::Assignment { lvalue, rvalue }, None);
            this.transform_expr(a, ResolutionMode::ContextIndependent)
        };
        if is_prefix {
            let call = build_call(self, expression);
            let assignment = build_assignment(self, call);
            statements.push(Stmt::Expr(assignment));
            let value = self.alloc(lvalue_source, ExprKind::DesugaredAssignmentValueReference { expression: unwrapped }, None);
            let value = self.transform_desugared_assignment_value_reference(value, ResolutionMode::ContextIndependent);
            let value = self.transform_expression_using_smartcast_info(value);
            statements.push(Stmt::Expr(value));
        } else {
            let t = self.resolved_type(expression);
            let unary = self.generate_temporary_variable(Name::new("<unary>"), expression, t, unary_variable_source);
            statements.push(Stmt::Decl(unary));
            let access = self.temporary_variable_access(unary, unary_variable_source);
            let access = self.transform_expression_using_smartcast_info(access);
            let call = build_call(self, access);
            let assignment = build_assignment(self, call);
            statements.push(Stmt::Expr(assignment));
            let access = self.temporary_variable_access(unary, unary_variable_source);
            let access = self.transform_expression_using_smartcast_info(access);
            statements.push(Stmt::Expr(access));
        }
        let last_type = match statements.last() {
            Some(Stmt::Expr(e)) => self.resolved_type(*e),
            _ => self.builtin_types().unit,
        };
        let annotations = self.arena.expr_annotations.get(&id).cloned();
        let block = self.alloc(desugared_source, ExprKind::Block { statements: statements.into() }, Some(last_type));
        if let Some(a) = annotations {
            self.arena.expr_annotations.insert(block, a);
        }
        block
    }

    /// `transformIndexedAccessAugmentedAssignment` (`a[i] += b`): resolved as
    /// `a.get(i).plusAssign(b)` or `a.set(i, a.get(i).plus(b))`.
    pub fn transform_indexed_access_augmented_assignment(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::IndexedAccessAugmentedAssignment { op, lhs_get_call, rhs, array_access_source } = self.kind(id).clone() else { unreachable!() };
        let source = self.e(id).source;
        let fake = source.with_kind(augmented_source_kind(op));
        // `enterCallArguments(indexedAccessAugmentedAssignment, listOf(rhs))`
        let lambdas: Vec<crate::dfa::host::DeclKey> = match self.kind(rhs) {
            ExprKind::AnonymousFunction(d) => vec![self.dkey(*d)],
            _ => Vec::new(),
        };
        let ar = self.xref(id);
        self.with_dfa(|d, h| d.enter_call_arguments(h, ar, false, &lambdas));
        // The get call: receiver and index arguments are resolved once.
        let receiver = self.explicit_receiver_of(lhs_get_call).expect("indexed access receiver");
        let receiver = self.transform_as_explicit_receiver(receiver, ResolutionMode::RECEIVER_RESOLUTION, false);
        self.set_explicit_receiver(lhs_get_call, Some(receiver));
        self.transform_call_arguments(lhs_get_call, ResolutionMode::CONTEXT_DEPENDENT);
        let get_call = self.transform_function_call_internal(lhs_get_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        // `lhsGetCall.transformSingle(transformer, ContextIndependent)`: not the mode of a
        // receiver, so inside a PCLA lambda a type variable it returns is not semi-fixed and the
        // operator calls on it are BUILDER_INFERENCE_STUB_RECEIVER (`this[0] += "K"` in
        // `buildList`).
        let get_call = self.complete_call(get_call, &ResolutionMode::ContextIndependent, false);
        let right = self.transform_expr(rhs, ResolutionMode::CONTEXT_DEPENDENT);
        self.with_dfa(|d, h| d.exit_call_arguments(h));
        // a.get(b).plusAssign(c)
        let assign_call = self.build_operator_call(assign_operator_name(op), fake, Source::NONE, get_call, vec![right]);
        self.copy_expr_annotations(id, assign_call);
        let resolved_assign = self.transform_function_call_internal(assign_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        let assign_ok = self.candidate_is_successful(resolved_assign) == Some(true);
        let choose_assign = |this: &mut Self| {
            let r = this.xref(resolved_assign);
            this.with_dfa(|d, h| d.enter_function_call(h, r));
            let completed = this.complete_call(resolved_assign, &ResolutionMode::ContextIndependent, false);
            this.analyze_remaining_lambda_arguments(completed);
            this.with_dfa(|d, h| d.exit_function_call(h, r, true, true));
            completed
        };
        // a.set(b, a.get(b).plus(c))
        let operator_call = self.build_operator_call(simple_operator_name(op), fake, Source::NONE, get_call, vec![right]);
        self.copy_expr_annotations(id, operator_call);
        let operator_call = self.transform_function_call_internal(operator_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        let operator_ok = self.candidate_is_successful(operator_call) == Some(true);
        // If `plus` is already inapplicable, `set` is not tried.
        if assign_ok && !operator_ok {
            return choose_assign(self);
        }
        let index_args = self.raw_arguments_of(get_call).unwrap_or_default();
        let mut set_args: Vec<ExprId> = index_args.iter().map(|a| a.expr).collect();
        set_args.push(operator_call);
        let set_call = self.build_operator_call(Name::identifier("set"), array_access_source, Source::NONE, receiver, set_args);
        self.copy_expr_annotations(id, set_call);
        // `resolveCandidateForAssignmentOperatorCall`: context-dependent like the other options, so
        // an unchosen `set` is not completed (and reports nothing).
        let set_call = self.transform_function_call_internal(set_call, ResolutionMode::CONTEXT_DEPENDENT, CallResolutionMode::OptionForAugmentedAssignment);
        let set_ok = self.candidate_is_successful(set_call) == Some(true);
        let choose_set = |this: &mut Self| {
            let r = this.xref(set_call);
            this.with_dfa(|d, h| d.enter_function_call(h, r));
            let set_call = this.complete_call(set_call, &ResolutionMode::ContextIndependent, false);
            this.analyze_remaining_lambda_arguments(set_call);
            this.with_dfa(|d, h| d.exit_function_call(h, r, true, true));
            let unit = this.builtin_types().unit;
            this.alloc(source.with_kind(Desugaring::IndexedAssignmentCoercionBlock), ExprKind::Block { statements: vec![Stmt::Expr(set_call)].into() }, Some(unit))
        };
        match (assign_ok, set_ok) {
            (true, true) => {
                let r = choose_assign(self);
                self.report_operator_ambiguity(r, source, set_call);
                r
            }
            (true, false) => choose_assign(self),
            (false, true) => choose_set(self),
            (false, false) => {
                // `reportUnresolvedReference`: `ConeUnresolvedNameError(operation.operator)`.
                let r = choose_assign(self);
                self.report_unresolved_augmented_operator(r, source, augmented_operator_token(op));
                r
            }
        }
    }
}

/// `ImplicitBoundSymbol` → `FirThisOwnerSymbol`.
pub fn this_owner(b: ImplicitBoundSymbol) -> ThisOwner {
    match b {
        ImplicitBoundSymbol::Class(c) => ThisOwner::Class(c),
        ImplicitBoundSymbol::ExtensionReceiver(c) => ThisOwner::ExtensionReceiver(c),
        ImplicitBoundSymbol::ContextParameter { parameter, .. } => ThisOwner::ContextReceiver(parameter, 0),
    }
}

/// `FirOperation.toAugmentedAssignSourceKind`.
fn augmented_source_kind(op: AugmentedOperator) -> Desugaring {
    match op {
        AugmentedOperator::PlusAssign => Desugaring::DesugaredPlusAssign,
        AugmentedOperator::MinusAssign => Desugaring::DesugaredMinusAssign,
        AugmentedOperator::TimesAssign => Desugaring::DesugaredTimesAssign,
        AugmentedOperator::DivAssign => Desugaring::DesugaredDivAssign,
        AugmentedOperator::RemAssign => Desugaring::DesugaredRemAssign,
    }
}

/// `FirOperation.operator` of an augmented assignment.
fn augmented_operator_token(op: AugmentedOperator) -> &'static str {
    match op {
        AugmentedOperator::PlusAssign => "+=",
        AugmentedOperator::MinusAssign => "-=",
        AugmentedOperator::TimesAssign => "*=",
        AugmentedOperator::DivAssign => "/=",
        AugmentedOperator::RemAssign => "%=",
    }
}

/// `FirOperationNameConventions.ASSIGNMENTS`.
fn assign_operator_name(op: AugmentedOperator) -> Name {
    Name::identifier(match op {
        AugmentedOperator::PlusAssign => "plusAssign",
        AugmentedOperator::MinusAssign => "minusAssign",
        AugmentedOperator::TimesAssign => "timesAssign",
        AugmentedOperator::DivAssign => "divAssign",
        AugmentedOperator::RemAssign => "remAssign",
    })
}

/// `FirOperationNameConventions.ASSIGNMENTS_TO_SIMPLE_OPERATOR`.
fn simple_operator_name(op: AugmentedOperator) -> Name {
    Name::identifier(match op {
        AugmentedOperator::PlusAssign => "plus",
        AugmentedOperator::MinusAssign => "minus",
        AugmentedOperator::TimesAssign => "times",
        AugmentedOperator::DivAssign => "div",
        AugmentedOperator::RemAssign => "rem",
    })
}

#[allow(unused)]
fn is_real(s: Source) -> bool {
    s.kind == SrcKind::Real
}
