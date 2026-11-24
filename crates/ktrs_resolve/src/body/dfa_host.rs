//! [`DfaHost`] over the resolved tree: the FIR facts `FirDataFlowAnalyzer` reads from elements
//! (`resolvedType`, `calleeReference.symbol`, `dispatchReceiver`, `symbol.fir.isVar`, ...),
//! answered from the arenas being resolved, and expression identities (`ExprRef`, stable for
//! the lifetime of the file's `DataFlowAnalyzerContext`).
//!
//! Contracts of callees are answered by `crate::contracts`. Not modeled yet (answers are
//! conservative: no smart cast is derived from them): `equals` override contracts, equality bound types,
//! sealed/enum siblings and explicit backing fields.

use std::cell::RefCell;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{BodyId, ClassKind, DeclKind, Expr, ExprId, ExprKind, HirFile, LiteralValue, Modality, Modifiers, Reference, ResolvedReferenceKind, ResolvedSymbol, Stmt, ThisOwner, Visibility};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin};
use ktrs_sema::typesystem::{LanguageVersion, TypeContext};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::dfa::cfg::builder::LambdaLastStatement;
use crate::dfa::contracts::EventOccurrencesRange;
use crate::dfa::host::*;
use crate::tower_data::ImplicitBoundSymbol;

use super::transformer::BodyResolver;
use super::LocalSymbol;

/// `ExprRef` ↔ (arena, expression).
#[derive(Default)]
pub struct ExprRefTable {
    refs: Vec<(Option<BodyId>, ExprId)>,
    index: FxHashMap<(Option<BodyId>, ExprId), ExprRef>,
}

impl ExprRefTable {
    fn get(&mut self, body: Option<BodyId>, e: ExprId) -> ExprRef {
        if let Some(r) = self.index.get(&(body, e)) {
            return *r;
        }
        let r = ExprRef(self.refs.len() as u32);
        self.refs.push((body, e));
        self.index.insert((body, e), r);
        r
    }
}

pub type ExprRefs = RefCell<ExprRefTable>;

impl BodyResolver {
    /// `isPrivateToThisInvisibleAccess(access, symbolFromSmartCast = field)`: a private field
    /// that is private to `this` (its type uses a variant type parameter of its class against
    /// the variance), accessed on a dispatch receiver other than that class' `this`.
    fn is_private_to_this_invisible_access(&self, body: Option<BodyId>, dispatch_receiver: Option<ExprId>, field: CallableSymbol) -> bool {
        let Some(receiver) = dispatch_receiver else { return false };
        if crate::visibility::callable_visibility(self.r, field) != ktrs_sema::hir::Visibility::Private {
            return false;
        }
        let Some(class) = crate::member_scopes::containing_class_lookup_tag(field).and_then(|id| self.r.class_like(self.session, id)) else { return false };
        if !crate::checkers::expression::private_to_this::is_private_to_this_by_signature(self.r, self.session, crate::member_scopes::unwrap_fake_overrides(field), class) {
            return false;
        }
        let Some(arena) = self.arena_of(body) else { return false };
        let mut receiver = receiver;
        while let Some(ExprKind::SmartCast { original, .. }) = arena.exprs.get(receiver.idx()).map(|e| &e.kind) {
            receiver = *original;
        }
        !matches!(arena.exprs.get(receiver.idx()).map(|e| &e.kind), Some(ExprKind::QualifiedAccess { callee: Reference::BoundThis(this), .. }) if this.bound == Some(ktrs_sema::hir::ThisOwner::Class(class)))
    }

    /// The identity of an expression of the current arena.
    pub fn xref(&self, e: ExprId) -> ExprRef {
        self.expr_refs.borrow_mut().get(self.body_id, e)
    }

    /// The (arena, expression) of an `ExprRef`.
    pub fn deref_xref(&self, r: ExprRef) -> (Option<BodyId>, ExprId) {
        self.expr_refs.borrow().refs[r.0 as usize]
    }

    /// The expression of an `ExprRef` (current arena, an arena being resolved further out, or a
    /// published body).
    pub(crate) fn expr_of(&self, r: ExprRef) -> Option<&Expr> {
        let (body, e) = self.deref_xref(r);
        self.arena_of(body)?.exprs.get(e.idx())
    }

    pub fn xref_in(&self, body: Option<BodyId>, e: ExprId) -> ExprRef {
        self.expr_refs.borrow_mut().get(body, e)
    }

    /// The `DeclKey` of a declaration of the current arena.
    pub fn dkey(&self, d: ktrs_sema::hir::DeclId) -> DeclKey {
        DeclKey { body: self.body_id, decl: d }
    }

    fn version_at_least(&self, major: u8, minor: u8) -> bool {
        self.r.language(self.session).language_version >= LanguageVersion { major, minor }
    }

    fn dfa_symbol(s: ResolvedSymbol) -> Option<DfaSymbol> {
        match s {
            ResolvedSymbol::Callable(c) => Some(DfaSymbol::Callable(c)),
            ResolvedSymbol::Class(c) => Some(DfaSymbol::Class(c)),
            ResolvedSymbol::TypeParameter(_) => None,
        }
    }

    fn callee_info(&self, s: ResolvedSymbol) -> Option<Callee> {
        // `unwrapFakeOverridesIfNecessary` (`unwrapFakeOverridesAccountingForExplicitBackingFields`):
        // each access of `c.p` on `c: C<*>` captures the star projection anew, so its substitution
        // override differs between accesses; the variable is the one of the declaration.
        let s = match s {
            ResolvedSymbol::Callable(c) => ResolvedSymbol::Callable(crate::member_scopes::unwrap_substitution_overrides(c)),
            s => s,
        };
        let symbol = Self::dfa_symbol(s)?;
        let (is_variable, is_singleton, is_context_parameter) = match s {
            ResolvedSymbol::Callable(c) => (
                matches!(c.kind(), CallableKind::Property | CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::Field | CallableKind::EnumEntry),
                c.kind() == CallableKind::EnumEntry,
                self.is_context_parameter(c),
            ),
            ResolvedSymbol::Class(c) => (false, matches!(c.data().like, ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Object)), false),
            ResolvedSymbol::TypeParameter(_) => (false, false, false),
        };
        Some(Callee { symbol, is_variable, is_context_parameter, is_singleton })
    }

    /// `FirBasedSymbol.isContextParameter()`: a value parameter of kind context parameter (or
    /// legacy context receiver). An access of one is an implicit variable (`VariableStorage`), the
    /// same as the implicit context argument of a call.
    fn is_context_parameter(&self, c: CallableSymbol) -> bool {
        if c.kind() != CallableKind::ValueParameter {
            return false;
        }
        let decl = match c.data().origin {
            Origin::Source { file, decl, .. } => Some(&self.r.hir_file(file).decl(decl).kind),
            Origin::Local { body, decl, .. } => self.arena_of(Some(body)).map(|a| &a.decl(decl).kind),
            _ => None,
        };
        matches!(decl, Some(DeclKind::ValueParameter(v)) if v.kind != ktrs_sema::hir::ValueParameterKind::Regular)
    }
}

impl DfaHost for BodyResolver {
    fn type_context(&self) -> TypeContext<'_> {
        self.ctx
    }

    fn features(&self) -> DfaFeatures {
        DfaFeatures {
            unstable_smartcast_on_delegated_properties: self.version_at_least(2, 3),
            allow_smart_casts_on_value_class_underlying_properties: false,
            prohibit_not_null_smart_casts_based_on_flexible_components_in_equalities: self.version_at_least(2, 5),
            prohibit_illegal_not_null_smart_casts_in_equalities: self.version_at_least(2, 5),
            strict_equals: false,
            dfa_boolean_variables: self.version_at_least(2, 0),
            infer_more_implications_from_boolean_expressions: self.version_at_least(2, 1),
        }
    }

    fn hir_file(&self) -> &HirFile {
        self.file
    }

    fn source_node(&self, r: ExprRef) -> ktrs_sema::hir::Src {
        self.expr_of(r).map_or(ktrs_sema::hir::Src::NONE, |e| e.source.node)
    }

    fn shape(&self, r: ExprRef) -> ExprShape {
        let (body, _) = self.deref_xref(r);
        let Some(e) = self.expr_of(r) else { return ExprShape::Other };
        let x = |id: ExprId| self.xref_in(body, id);
        match &e.kind {
            ExprKind::SmartCast { original, .. } => ExprShape::SmartCast { original: x(*original) },
            ExprKind::SafeCall { receiver, selector, kind, .. } => ExprShape::SafeCall { receiver: x(*receiver), selector: Some(x(*selector)), kind: *kind },
            ExprKind::CheckedSafeCallSubject { original_receiver } => ExprShape::CheckedSafeCallSubject { original_receiver: x(*original_receiver) },
            ExprKind::CheckNotNull { argument } => ExprShape::CheckNotNull { argument: x(*argument) },
            ExprKind::DesugaredAssignmentValueReference { expression } => ExprShape::DesugaredAssignmentValueReference { expression: x(*expression) },
            ExprKind::ResolvedQualifier(q) => {
                let class = q.symbol.map(|s| match s.data().like {
                    ClassLikeKind::TypeAlias => self.fully_expanded_type(crate::member_scopes::default_type(s)).class_id().and_then(|c| self.r.class_like(self.session, c)).unwrap_or(s),
                    _ => s,
                });
                let singleton_object = q.accessed_object.filter(|o| matches!(o.data().like, ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Object))).map(DfaSymbol::Class);
                ExprShape::ResolvedQualifier { class, singleton_object }
            }
            ExprKind::CallableReference { .. } => ExprShape::CallableReference,
            ExprKind::Literal { value, .. } => ExprShape::Literal(match value {
                LiteralValue::Null => LiteralConst::Null,
                LiteralValue::Bool(b) => LiteralConst::Bool(*b),
                _ => LiteralConst::Other,
            }),
            ExprKind::AnonymousFunction(d) => ExprShape::AnonymousFunction(DeclKey { body, decl: *d }),
            ExprKind::WhenSubject { variable } => {
                let subject = variable.and_then(|v| {
                    let arena = if body == self.body_id { Some(&self.arena) } else { self.saved_arena(body) };
                    match &arena?.decls.get(v.idx())?.kind {
                        DeclKind::Property(p) => p.initializer.map(|i| x(i.root)),
                        _ => None,
                    }
                });
                let variable = variable.filter(|_| body == self.body_id).and_then(|v| match self.local_symbols.get(v.idx()).copied().flatten() {
                    Some(super::LocalSymbol::Callable(c)) => self.callee_info(ResolvedSymbol::Callable(c)),
                    _ => None,
                });
                ExprShape::WhenSubject { subject, variable }
            }
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } => ExprShape::ThisReceiver {
                bound: t.bound.map(|b| match b {
                    ThisOwner::Class(c) => DfaSymbol::Class(c),
                    ThisOwner::ExtensionReceiver(c) => DfaSymbol::ExtensionReceiver(c),
                    ThisOwner::ContextReceiver(c, _) => DfaSymbol::Callable(c),
                }),
            },
            ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. } | ExprKind::ComponentCall { callee, resolved, .. } => {
                // `FirReference.symbol`: a `FirResolvedErrorReference` is a resolved named
                // reference too (an invisible member keeps its smart casts).
                // A `FirNamedReferenceWithCandidate` gives its `candidateSymbol` (a call that is
                // not completed yet: every access to a value of a type variable's type inside a
                // PCLA lambda); the receivers of such an access are its candidate's.
                let candidate = match callee {
                    Reference::WithCandidate { candidate, .. } => self.calls.candidates.get(candidate.0 as usize).cloned(),
                    _ => None,
                };
                let callee = match callee {
                    Reference::ResolvedNamed { symbol, .. } => self.callee_info(*symbol),
                    Reference::ResolvedError(e) => self.callee_info(e.symbol),
                    Reference::WithCandidate { .. } => candidate.as_ref().and_then(|c| c.symbol().callable()).and_then(|c| self.callee_info(ResolvedSymbol::Callable(c))),
                    _ => None,
                };
                let candidate_receiver = |a: Option<crate::calls::atoms::AtomRef>| a.and_then(|a| a.expr.expr());
                let (dispatch_receiver, extension_receiver) = match &candidate {
                    Some(c) => (candidate_receiver(c.dispatch_receiver()), candidate_receiver(c.chosen_extension_receiver())),
                    None => (resolved.as_ref().and_then(|a| a.dispatch_receiver).map(x), resolved.as_ref().and_then(|a| a.extension_receiver).map(x)),
                };
                ExprShape::Resolvable {
                    callee,
                    dispatch_receiver,
                    extension_receiver,
                    is_property_access: matches!(e.kind, ExprKind::QualifiedAccess { .. }),
                }
            }
            _ => ExprShape::Other,
        }
    }

    fn resolved_type(&self, r: ExprRef) -> Option<TypeId> {
        self.expr_of(r).and_then(|e| e.ty)
    }

    fn variable_decl_info(&self, symbol: DfaSymbol) -> VariableDeclInfo {
        let c = match symbol {
            DfaSymbol::Class(_) => return VariableDeclInfo::NotAVariable,
            DfaSymbol::ExtensionReceiver(_) => return VariableDeclInfo::ValueParameter,
            DfaSymbol::Callable(c) => c,
        };
        let status = c.data().status.get().copied();
        let is_var = self.is_var(c);
        match c.kind() {
            CallableKind::Function | CallableKind::Constructor | CallableKind::AnonymousFunction | CallableKind::PropertyAccessor => VariableDeclInfo::NotAVariable,
            CallableKind::EnumEntry => VariableDeclInfo::EnumEntry,
            CallableKind::ValueParameter => VariableDeclInfo::ValueParameter,
            CallableKind::Field => VariableDeclInfo::Field { is_val: !is_var },
            CallableKind::LocalVariable | CallableKind::Property | CallableKind::SyntheticProperty => {
                let decl = match c.data().origin {
                    Origin::Source { file, decl, .. } => Some(self.r.hir_file(file).decl(decl).clone()),
                    Origin::Local { body, decl, .. } => {
                        let arena = if Some(body) == self.body_id { Some(&self.arena) } else { self.saved_arena(Some(body)) };
                        arena.map(|a| a.decls[decl.idx()].clone()).or_else(|| self.phase.resolved(self.file.id, body).map(|b| b.arena.decls[decl.idx()].clone()))
                    }
                    _ => None,
                };
                let (is_delegated, has_custom_getter, is_implicit_when_subject, is_lateinit) = match &decl {
                    Some(d) => match &d.kind {
                        DeclKind::Property(p) => {
                            let custom = p.getter.is_some_and(|g| {
                                let gd = match c.data().origin {
                                    Origin::Source { file, .. } => self.r.hir_file(file).decl(g).clone(),
                                    _ => match &self.arena.decls.get(g.idx()) {
                                        Some(d) => (*d).clone(),
                                        None => return false,
                                    },
                                };
                                matches!(gd.kind, DeclKind::PropertyAccessor(a) if !a.is_default)
                            });
                            (p.delegate.is_some(), custom, d.origin == ktrs_sema::hir::DeclOrigin::ImplicitWhenSubject, d.modifiers.has(Modifiers::LATEINIT))
                        }
                        _ => (false, false, false, false),
                    },
                    None => (false, c.kind() == CallableKind::SyntheticProperty, false, status.is_some_and(|s| s.has(sf::LATEINIT))),
                };
                let is_local = matches!(c.data().origin, Origin::Local { .. }) && c.kind() == CallableKind::LocalVariable;
                let visibility = status.map(|s| s.visibility);
                let modality = status.map(|s| s.modality);
                let is_final = modality.is_none_or(|m| m == Modality::Final)
                    && c.data().dispatch_class.is_none_or(|dc| self.r.class_like(self.session, dc).is_none_or(|k| self.r.modality(k) == Modality::Final || !status.is_some_and(|s| s.has(sf::OVERRIDE)) || modality == Some(Modality::Final)));
                VariableDeclInfo::Property(PropertyInfo {
                    is_expect: status.is_some_and(|s| s.has(sf::EXPECT)),
                    is_delegated,
                    is_delegated_member: crate::member_scopes::is_delegated(c),
                    is_local,
                    is_var,
                    is_lateinit,
                    is_instance_extension: c.data().signature.get().is_some_and(|s| s.receiver.is_some()),
                    has_custom_getter,
                    is_private: matches!(visibility, Some(Visibility::Private)),
                    is_final,
                    is_effectively_local: matches!(c.data().origin, Origin::Local { .. }),
                    is_implicit_when_subject,
                })
            }
        }
    }

    fn is_in_current_or_friend_module(&self, symbol: DfaSymbol) -> bool {
        // `originalOrSelf().moduleData`: substitution and intersection overrides belong to the
        // module of the overridden declaration.
        let origin = match symbol {
            DfaSymbol::Callable(c) | DfaSymbol::ExtensionReceiver(c) => crate::member_scopes::unwrap_fake_overrides(c).data().origin,
            DfaSymbol::Class(c) => c.data().origin,
        };
        match origin.session() {
            Some(s) => s == self.session || self.r.session(self.session).friends.contains(&s),
            None => false,
        }
    }

    fn is_value_class_underlying_property(&self, _symbol: DfaSymbol) -> bool {
        false
    }

    fn symbol_type(&self, symbol: CallableSymbol) -> TypeId {
        super::implicit::return_type(self.phase, symbol)
    }

    fn local_property_symbol(&self, decl: DeclKey) -> Option<CallableSymbol> {
        let s = if decl.body == self.body_id {
            self.local_symbol(decl.decl)
        } else if decl.body.is_none() {
            self.decl_ref_symbol(ktrs_sema::hir::DeclRef::File(decl.decl))
        } else {
            self.phase.resolved(self.file.id, decl.body?).and_then(|b| b.decl_symbols.get(decl.decl.idx()).copied().flatten())
        };
        match s {
            Some(LocalSymbol::Callable(c)) => Some(c),
            _ => None,
        }
    }

    fn local_property_decl(&self, symbol: CallableSymbol) -> Option<DeclKey> {
        match symbol.data().origin {
            Origin::Local { file, body, decl, .. } if file == self.file.id => Some(DeclKey { body: Some(body), decl }),
            Origin::Source { file, decl, .. } if file == self.file.id => Some(DeclKey { body: None, decl }),
            _ => None,
        }
    }

    /// `FirRegularClassSymbol.getSealedSiblings()` (`FirSealedSiblingsCalculator.collectSealedSiblingsFor`):
    /// the classes of the sealed hierarchies of `class`'s supertypes that are not its
    /// supertypes and can't be its subtypes. `isJavaNonAbstractSealed` classes are not part of
    /// the universe, as in `collect_all_subclasses_if_sealed`.
    fn sealed_siblings(&self, class: ClassId) -> Vec<DfaSymbol> {
        let Some(symbol) = self.r.class_like(self.session, class).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))) else { return Vec::new() };
        let is_final = |c: ClassSymbol| self.r.modality(c) == Modality::Final;
        let is_class = |c: ClassSymbol| self.r.class_kind(c) == Some(ClassKind::Class);
        self.relevant_sealed_universe(symbol)
            .into_iter()
            .filter(|&other| (is_final(symbol) || is_final(other) || is_class(symbol) && is_class(other)) && !self.is_subclass_of(other, symbol))
            .map(DfaSymbol::Class)
            .collect()
    }

    /// `FirEnumEntrySymbol.getEnumSiblings()`: the other entries of the entry's enum class.
    fn enum_siblings(&self, entry: CallableSymbol) -> Vec<DfaSymbol> {
        let return_type = super::implicit::return_type(self.phase, entry);
        let Some(class) = return_type.class_id().and_then(|c| self.r.class_like(self.session, c)) else { return Vec::new() };
        let Some(members) = crate::java::facade::class_members(class) else { return Vec::new() };
        members.enum_entries.iter().filter(|e| **e != entry).map(|e| DfaSymbol::Callable(*e)).collect()
    }

    fn is_class_visible_for_smartcast(&self, class: ClassId) -> Option<bool> {
        let c = self.r.class_like(self.session, class)?;
        matches!(c.data().like, ClassLikeKind::Class(_)).then_some(true)
    }

    fn call_contract_info(&self, call: ExprRef) -> Option<CallContractInfo> {
        self.contract_info_of_call(call)
    }

    /// `computeEqualsOverrideContract(type, trustExpectClasses = false) == SAFE_FOR_SMART_CAST`
    /// (FirEqualsOverrideHelpers.kt): a final class of the type whose `equals` and whose
    /// superclasses' `equals` are not overridden (sealed classes, generated `equals` of data and
    /// value classes and trusted dependencies never reach `SAFE_FOR_SMART_CAST`).
    fn equals_is_safe_for_smart_cast(&self, left_type: TypeId) -> bool {
        let mut classes = Vec::new();
        self.collect_symbols_for_type(left_type, &mut classes);
        let is_final = |c: ClassSymbol| self.r.modality(c) == Modality::Final;
        if !classes.iter().any(|c| is_final(*c) && self.declared_equals_is_safe_for_smart_cast(*c)) {
            return false;
        }
        classes.iter().all(|c| {
            crate::scopes::lookup_super_classes(self.r, self.session, *c, &|k| self.r.supertypes(k).to_vec()).iter().all(|(t, _)| {
                self.type_context().fully_expanded_type(*t).class_id().and_then(|id| self.r.class_like(self.session, id)).is_none_or(|k| self.declared_equals_is_safe_for_smart_cast(k))
            })
        })
    }

    fn equality_bound_type(&self, _left_type: TypeId) -> Option<TypeId> {
        None
    }

    /// `processBackingFieldAccess` / `tryAccessExplicitFieldSymbol`: the type of the visible
    /// explicit backing field of an effectively final property, outside public-API inline
    /// functions; for a substitution or intersection override, its copy of the field (with the
    /// substituted type), unless the field is private to `this` and accessed on another
    /// receiver (`isPrivateToThisInvisibleAccess`).
    fn explicit_backing_field_type(&self, access: ExprRef) -> Option<TypeId> {
        let (body, _) = self.deref_xref(access);
        let ExprKind::QualifiedAccess { callee, resolved, .. } = &self.expr_of(access)?.kind else { return None };
        let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(property), kind: ResolvedReferenceKind::PropertyWithExplicitBackingField { has_visible_backing_field: true }, .. } = callee else {
            return None;
        };
        if self.context.public_api_inline_function.is_some() {
            return None;
        }
        let is_effectively_final = crate::member_scopes::status(*property).modality == Modality::Final
            || property.data().dispatch_class.and_then(|c| self.r.class_like(self.session, c)).is_some_and(|c| {
                self.r.modality(c) == Modality::Final && self.r.class_kind(c) != Some(ClassKind::EnumClass)
            });
        if !is_effectively_final {
            return None;
        }
        let field = crate::member_scopes::explicit_backing_field_of(self.call_session().scope_session.env, *property)?;
        if self.is_private_to_this_invisible_access(body, resolved.as_ref().and_then(|r| r.dispatch_receiver), field) {
            return None;
        }
        Some(super::implicit::return_type(self.phase, field))
    }

    fn equality_bound_type_of_parameter_access(&self, _access: ExprRef) -> Option<TypeId> {
        None
    }

    fn report_smartcast_to_type_variable(&mut self, _e: ExprRef) {}

    fn this_delegation_target(&self, constructor: DeclKey) -> Option<DeclKey> {
        // The resolved delegated constructor call: the root of its published body for a
        // non-local constructor, the updated declaration of a local one.
        let (arena, root) = match constructor.body {
            None => {
                let DeclKind::Constructor(c) = &self.file.decl(constructor.decl).kind else { return None };
                let published = self.phase.resolved(self.file.id, c.delegated_call?.body)?;
                (&published.arena, published.root)
            }
            Some(_) => {
                let arena = self.arena_of(constructor.body)?;
                let DeclKind::Constructor(c) = &arena.decls.get(constructor.decl.idx())?.kind else { return None };
                (arena, c.delegated_call?.root)
            }
        };
        let ExprKind::DelegatedConstructorCall { is_this: true, callee, .. } = &arena.exprs.get(root.idx())?.kind else { return None };
        let target = match callee {
            Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
            Reference::ResolvedError(e) => e.symbol.callable()?,
            _ => return None,
        };
        if target.kind() != CallableKind::Constructor {
            return None;
        }
        // A constructor declared in the same class (the same arena of this file).
        match target.data().origin {
            Origin::Source { file, decl, .. } if file == self.file.id && constructor.body.is_none() => Some(DeclKey { body: None, decl }),
            Origin::Local { file, body, decl, .. } if file == self.file.id && constructor.body == Some(body) => Some(DeclKey { body: Some(body), decl }),
            _ => None,
        }
    }

    fn anonymous_function_last_statement(&self, f: DeclKey) -> LambdaLastStatement {
        let arena = if f.body == self.body_id { Some(&self.arena) } else { self.saved_arena(f.body) };
        let Some(arena) = arena else { return LambdaLastStatement::None };
        let DeclKind::AnonymousFunction(af) = &arena.decls[f.decl.idx()].kind else { return LambdaLastStatement::None };
        let Some(body) = af.body else { return LambdaLastStatement::None };
        let ExprKind::Block { statements } = &arena.expr(body.root).kind else { return LambdaLastStatement::None };
        match statements.last() {
            None => LambdaLastStatement::None,
            Some(Stmt::Expr(e)) => match &arena.expr(*e).kind {
                ExprKind::Return { target: ktrs_sema::hir::ReturnTarget::AnonymousFunction(ktrs_sema::hir::DeclRef::Local(t)), .. } if *t == f.decl && arena.expr(*e).source.is_real() => {
                    LambdaLastStatement::ExplicitReturnToSelf
                }
                _ => LambdaLastStatement::Expression(self.xref_in(f.body, *e)),
            },
            Some(Stmt::Decl(_)) => LambdaLastStatement::NonExpression,
        }
    }

    fn return_result(&self, ret: ExprRef) -> Option<ExprRef> {
        let (body, _) = self.deref_xref(ret);
        match &self.expr_of(ret)?.kind {
            ExprKind::Return { result, .. } => Some(self.xref_in(body, *result)),
            _ => None,
        }
    }

    fn invocation_kind(&self, f: DeclKey) -> Option<EventOccurrencesRange> {
        let arena = if f.body == self.body_id { &self.arena } else { self.saved_arena(f.body)? };
        let DeclKind::AnonymousFunction(af) = &arena.decls[f.decl.idx()].kind else { return None };
        af.resolved.as_ref()?.invocation_kind.map(|k| match k {
            ktrs_sema::hir::InvocationKind::AtMostOnce => EventOccurrencesRange::AtMostOnce,
            ktrs_sema::hir::InvocationKind::ExactlyOnce => EventOccurrencesRange::ExactlyOnce,
            ktrs_sema::hir::InvocationKind::AtLeastOnce => EventOccurrencesRange::AtLeastOnce,
            ktrs_sema::hir::InvocationKind::Unknown => EventOccurrencesRange::Unknown,
        })
    }

    fn inline_status(&self, f: DeclKey) -> InlineStatus {
        let arena = if f.body == self.body_id { Some(&self.arena) } else { self.saved_arena(f.body) };
        let Some(DeclKind::AnonymousFunction(af)) = arena.map(|a| &a.decls[f.decl.idx()].kind) else { return InlineStatus::Unknown };
        match af.resolved.as_ref().map(|r| r.inline_status) {
            Some(ktrs_sema::hir::InlineStatus::Inline) => InlineStatus::Inline,
            Some(ktrs_sema::hir::InlineStatus::CrossInline) => InlineStatus::CrossInline,
            Some(ktrs_sema::hir::InlineStatus::NoInline) => InlineStatus::NoInline,
            _ => InlineStatus::Unknown,
        }
    }

    fn lambda_argument_parent(&self, f: DeclKey) -> Option<ExprRef> {
        let arena = if f.body == self.body_id { &self.arena } else { self.saved_arena(f.body)? };
        let DeclKind::AnonymousFunction(af) = &arena.decls[f.decl.idx()].kind else { return None };
        Some(self.xref_in(f.body, af.resolved.as_ref()?.lambda_argument_parent?))
    }

    fn implicit_values(&self) -> Vec<(DfaSymbol, TypeId)> {
        self.context
            .tower_data_context()
            .implicit_value_storage
            .implicit_values()
            .iter()
            .map(|v| {
                let s = match v.bound_symbol {
                    ImplicitBoundSymbol::Class(c) => DfaSymbol::Class(c),
                    ImplicitBoundSymbol::ExtensionReceiver(c) => DfaSymbol::ExtensionReceiver(c),
                    ImplicitBoundSymbol::ContextParameter { parameter, .. } => DfaSymbol::Callable(parameter),
                };
                (s, v.original_type())
            })
            .collect()
    }

    fn implicit_updated(&mut self, symbol: DfaSymbol, ty: TypeId) {
        let b = match symbol {
            DfaSymbol::Class(c) => ImplicitBoundSymbol::Class(c),
            DfaSymbol::ExtensionReceiver(c) => ImplicitBoundSymbol::ExtensionReceiver(c),
            DfaSymbol::Callable(c) => {
                let owner = self
                    .context
                    .tower_data_context()
                    .implicit_value_storage
                    .implicit_values()
                    .iter()
                    .find_map(|v| match v.bound_symbol {
                        ImplicitBoundSymbol::ContextParameter { parameter, owner } if parameter == c => Some(owner),
                        _ => None,
                    });
                match owner {
                    Some(owner) => ImplicitBoundSymbol::ContextParameter { parameter: c, owner },
                    None => return,
                }
            }
        };
        self.context.tower_data_context().implicit_value_storage.replace_implicit_value_type(b, ty);
    }
}

impl BodyResolver {
    /// `relevantSealedUniverseCache`: the members of the sealed hierarchies above `symbol` that
    /// are not its supertypes.
    /// `collectSymbolsForType`: the classes of a type (intersection components, type
    /// parameter bounds, supertypes of captured types; flexible types by their lower bound).
    pub(super) fn collect_symbols_for_type(&self, t: TypeId, out: &mut Vec<ClassSymbol>) {
        let t = self.type_context().fully_expanded_type(t.lower_bound_if_flexible());
        match t.kind() {
            TypeKind::DefinitelyNotNull { original } => self.collect_symbols_for_type(*original, out),
            TypeKind::Class { class, .. } => {
                if let Some(c) = self.r.class_like(self.session, *class).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))) {
                    if !out.contains(&c) {
                        out.push(c);
                    }
                }
            }
            TypeKind::Intersection { types, .. } => types.iter().for_each(|t| self.collect_symbols_for_type(*t, out)),
            TypeKind::TypeParameter { param, .. } => param.data().bounds.get().into_iter().flatten().for_each(|b| self.collect_symbols_for_type(*b, out)),
            TypeKind::Captured { constructor, .. } => constructor.supertypes().iter().for_each(|t| self.collect_symbols_for_type(*t, out)),
            _ => {}
        }
    }

    /// `getDeclaredEqualsOverrideContract(...) == SAFE_FOR_SMART_CAST`.
    fn declared_equals_is_safe_for_smart_cast(&self, class: ClassSymbol) -> bool {
        let ids = standard_class_ids();
        let id = class.class_id();
        if id == ids.string || id == ids.any || id == ids.enum_ {
            return true;
        }
        let status = self.r.class_status(class);
        if id == ids.float || id == ids.double || status.has(sf::EXPECT) || status.has(sf::DATA) || status.has(sf::VALUE_CLASS) {
            return false;
        }
        let mut declares_equals = false;
        crate::member_scopes::FirScope::process_functions_by_name(self.ss.declared_member_scope(class), ktrs_sema::name::Name::identifier("equals"), &mut |f| {
            let sig = crate::calls::symbol_utils::signature(f);
            let is_equals = sig.receiver.is_none()
                && sig.value_parameters.len() == 1
                && matches!(sig.value_parameters[0].ty.kind(), TypeKind::Class { class, nullable: true, .. } if *class == ids.any);
            declares_equals |= is_equals && f.data().dispatch_class == Some(id);
        });
        !declares_equals
    }

    fn relevant_sealed_universe(&self, symbol: ClassSymbol) -> Vec<ClassSymbol> {
        let mut result = Vec::new();
        let mut add_if_non_super = |other: ClassSymbol| {
            if !self.is_subclass_of(symbol, other) && !result.contains(&other) {
                result.push(other);
            }
        };
        for st in self.r.supertypes(symbol) {
            let expanded = self.type_context().fully_expanded_type(*st);
            let Some(s) = expanded.class_id().filter(|id| *id != standard_class_ids().any).and_then(|id| self.r.class_like(self.session, id)) else { continue };
            if !matches!(s.data().like, ClassLikeKind::Class(_)) {
                continue;
            }
            self.relevant_sealed_universe(s).into_iter().for_each(&mut add_if_non_super);
            self.collect_all_subclasses_if_sealed(s).into_iter().for_each(&mut add_if_non_super);
        }
        result
    }
}
