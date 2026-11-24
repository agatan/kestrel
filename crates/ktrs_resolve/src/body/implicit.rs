//! Implicit types: `ReturnTypeCalculatorWithJump` and `ImplicitBodyResolveComputationSession`.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! FirImplicitBodyResolve.kt, DeclarationApproximationUtils.kt, bareTypes.kt (subset) and
//! `extractLambdaInfoFromFunctionType` of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/inference/FirCallCompleterUtils.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! # Concurrency
//!
//! The computation status `Computing` is per thread ([`ComputingGuard`]); `Computed` is the
//! published `CallableData::return_type`. See the module documentation of `body` for why racing
//! computations of the same declaration on different threads are safe and deadlock-free.

use std::cell::RefCell;

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{AnonymousFunctionDecl, DeclId, DeclKind, Modality, Visibility};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::types::{attr_flags, ErrorKind, Projection, TypeId, TypeKind};
use ktrs_sema::typesystem::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration as Conf};
use ktrs_sema::typesystem::LanguageFeature;

use crate::member_scopes::copy_type::{can_have_deferred_return_type_calculation, CallableCopyTypeCalculator};

use super::cone::{ConeDiagnostic, DiagnosticKind};
use super::context::Container;
use super::transformer::BodyResolver;
use super::BodyPhase;

thread_local! {
    /// Declarations whose implicit type is being computed on this thread
    /// (`ImplicitBodyResolveComputationStatus.Computing`).
    static COMPUTING: RefCell<FxHashSet<CallableSymbol>> = RefCell::new(FxHashSet::default());
}

/// Membership of a declaration in the per-thread `Computing` set.
pub struct ComputingGuard(CallableSymbol, bool);

impl ComputingGuard {
    pub fn enter(symbol: CallableSymbol) -> ComputingGuard {
        let inserted = COMPUTING.with(|c| c.borrow_mut().insert(symbol));
        ComputingGuard(symbol, inserted)
    }
}

impl Drop for ComputingGuard {
    fn drop(&mut self) {
        if self.1 {
            COMPUTING.with(|c| c.borrow_mut().remove(&self.0));
        }
    }
}

fn is_computing(symbol: CallableSymbol) -> bool {
    COMPUTING.with(|c| c.borrow().contains(&symbol))
}

/// `recursionInImplicitTypeRef`.
pub fn recursion_error_type() -> TypeId {
    TypeId::error(ErrorKind::RecursionInImplicitTypes)
}

/// `ReturnTypeCalculatorWithJump.tryCalculateReturnType(declaration)` for any symbol, from any
/// thread: the published type, a deferred copy type, or the result of resolving the
/// declaration along its designation.
pub fn return_type(phase: &'static BodyPhase, symbol: CallableSymbol) -> TypeId {
    if let Some(t) = symbol.data().return_type.get() {
        return *t;
    }
    if symbol.kind() == CallableKind::SyntheticProperty {
        if let Some(g) = symbol.data().accessors.get().and_then(|a| a.getter) {
            return return_type(phase, g);
        }
    }
    let origin = symbol.data().origin;
    if can_have_deferred_return_type_calculation(symbol) {
        let session = origin.session().unwrap_or(ktrs_sema::symbols::SessionId(0));
        let env = phase.scope_session(session).env;
        if let Some(t) = CallableCopyTypeCalculator::CalculateDeferredForceLazyResolution.compute_return_type(env, symbol) {
            return t;
        }
    }
    match origin {
        Origin::Source { session, file, decl } => {
            if is_computing(symbol) {
                return recursion_error_type();
            }
            resolve_designated(phase, session, file, decl);
            match symbol.data().return_type.get() {
                Some(t) => *t,
                None => TypeId::error(ErrorKind::Other(format!("Cannot calculate return type of {}", symbol.name()).into())),
            }
        }
        Origin::Local { .. } => {
            if is_computing(symbol) {
                return recursion_error_type();
            }
            TypeId::error(ErrorKind::Other(format!("Local declaration {} is not resolved yet", symbol.name()).into()))
        }
        _ => TypeId::error(ErrorKind::Other(format!("No return type for {}", symbol.name()).into())),
    }
}

/// `resolveDeclaration`: resolves a non-local declaration (or the property owning an accessor,
/// backing field or parameter) with a fresh transformer along the designation file → outer
/// classes → declaration (`FirDesignatedBodyResolveTransformerForReturnTypeCalculator`).
pub fn resolve_designated(phase: &'static BodyPhase, session: ktrs_sema::symbols::SessionId, file: ktrs_sema::hir::FileId, decl: DeclId) {
    let r = phase.r;
    let (s, file_idx) = r.file_loc(file);
    debug_assert_eq!(s, session);
    let rs = r.session(session);
    let hir = rs.file(file_idx);
    // Accessors, backing fields and parameters are resolved with their owner.
    let target = owner_member(hir, rs, file_idx, decl);
    let mut path = Vec::new();
    let mut cur = rs.parents[file_idx as usize][target.idx()];
    while let Some(p) = cur {
        path.push(p);
        cur = rs.parents[file_idx as usize][p.idx()];
    }
    path.reverse();
    let mut t = BodyResolver::new(phase, session, file_idx, true);
    t.enter_file();
    t.resolve_along_designation(&path, target);
}

/// The member declaration that owns `decl` (a property for its accessors, backing field and
/// accessor parameters; a function for its parameters).
fn owner_member(hir: &ktrs_sema::hir::HirFile, rs: &crate::session::ResolveSession, file_idx: u32, decl: DeclId) -> DeclId {
    let parents = &rs.parents[file_idx as usize];
    if parents[decl.idx()].is_some() || hir.declarations.contains(&decl) {
        return decl;
    }
    // Not a member: search the members that contain it.
    let find_in = |members: &[DeclId]| -> Option<DeclId> {
        members.iter().copied().find(|&m| match &hir.decl(m).kind {
            DeclKind::Property(p) => p.getter == Some(decl) || p.setter == Some(decl) || p.backing_field == Some(decl) || p.context_parameters.contains(&decl),
            DeclKind::Function(f) => f.value_parameters.contains(&decl) || f.context_parameters.contains(&decl),
            DeclKind::Constructor(c) => c.value_parameters.contains(&decl),
            _ => false,
        })
    };
    if let Some(m) = find_in(&hir.declarations) {
        return m;
    }
    for d in &hir.decls {
        if let DeclKind::Class(c) = &d.kind {
            if let Some(m) = find_in(&c.declarations) {
                return m;
            }
        }
    }
    decl
}

impl BodyResolver {
    /// `returnTypeCalculator.tryCalculateReturnType(symbol)`.
    pub fn return_type_of(&mut self, symbol: CallableSymbol) -> TypeId {
        if let Some(t) = symbol.data().return_type.get() {
            return *t;
        }
        self.jump_to_local_class_member(symbol);
        return_type(self.phase, symbol)
    }

    /// Resolves the classes of `path` (outermost first) and then `target` in the innermost one.
    pub fn resolve_along_designation(&mut self, path: &[DeclId], target: DeclId) {
        match path.split_first() {
            None => self.transform_declaration(ktrs_sema::hir::DeclRef::File(target)),
            Some((&class, rest)) => {
                let sym = self.file_class(class);
                let label = self.file.decl(class).name;
                // `forRegularClassBody`: members see the primary constructor parameters.
                let r = ktrs_sema::hir::DeclRef::File(class);
                let DeclKind::Class(c) = self.decl(r).kind.clone() else { unreachable!("designation through a non-class") };
                let primary = self.primary_constructor_parameter_scopes(r, &c.declarations);
                let key = crate::dfa::host::DeclKey { body: None, decl: class };
                self.with_containing_class(sym, |this| {
                    this.with_switched_tower_data_mode_for_static_nested_class(sym, |this| {
                        this.with_scopes_for_class(sym, Some(label), primary, |this| {
                            this.with_container(Container::Class { symbol: sym, decl: key, is_anonymous_object: false }, |this| {
                                this.resolve_along_designation(rest, target)
                            })
                        })
                    })
                });
            }
        }
    }
}

// ------------------------------------------------------------------ local classes

/// The context of a local class body (`outerTowerDataContexts` and the designation through the
/// enclosing local classes of `ReturnTypeCalculatorWithJump`), saved when the class body is
/// entered: a member resolved on demand is transformed in it.
#[derive(Clone)]
pub struct LocalClassBodyContext {
    regular: super::context::RegularTowerDataContexts,
    containers: Vec<Container>,
    containing_class_declarations: Vec<ClassSymbol>,
    type_parameter_scopes: Vec<std::sync::Arc<[ktrs_sema::types::TypeParamId]>>,
    containing_declarations: Vec<crate::calls::ContainingDeclaration>,
    public_api_inline_function: Option<CallableSymbol>,
    is_inside_assignment_rhs: bool,
    is_inside_annotation_context: bool,
}

/// An entry of `designationMapForLocalClasses`: a member declaration (function or property) of
/// a local class whose body is being transformed.
#[derive(Clone)]
pub struct LocalClassMember {
    body: Option<ktrs_sema::hir::BodyId>,
    member: DeclId,
    class: std::rc::Rc<LocalClassBodyContext>,
}

impl BodyResolver {
    /// Makes the functions and properties of the local class whose body is the current context
    /// resolvable on demand (`runContractAndBodiesResolutionForLocalClass` creating its
    /// `ReturnTypeCalculatorWithJump`). Returns the registered keys for
    /// [`Self::exit_local_class_body`].
    pub fn enter_local_class_body(&mut self, members: &[DeclId]) -> Vec<DeclId> {
        let class = std::rc::Rc::new(LocalClassBodyContext {
            regular: self.context.regular.clone(),
            containers: self.context.containers.clone(),
            containing_class_declarations: self.context.containing_class_declarations.clone(),
            type_parameter_scopes: self.context.type_parameter_scopes.clone(),
            containing_declarations: self.calls.containing_declarations.clone(),
            public_api_inline_function: self.context.public_api_inline_function,
            is_inside_assignment_rhs: self.context.is_inside_assignment_rhs,
            is_inside_annotation_context: self.context.is_inside_annotation_context,
        });
        let mut keys = Vec::new();
        for &m in members {
            match &self.arena.decls[m.idx()].kind {
                DeclKind::Function(_) => keys.push((m, m)),
                // Accessors are resolved with their property.
                DeclKind::Property(p) => keys.extend([Some(m), p.getter, p.setter].into_iter().flatten().map(|d| (d, m))),
                _ => {}
            }
        }
        for &(key, member) in &keys {
            self.local_class_members.insert(key, LocalClassMember { body: self.body_id, member, class: class.clone() });
        }
        keys.into_iter().map(|(k, _)| k).collect()
    }

    /// The class body of [`Self::enter_local_class_body`] is complete: its members have types.
    pub fn exit_local_class_body(&mut self, keys: Vec<DeclId>) {
        for k in keys {
            self.local_class_members.remove(&k);
        }
    }

    /// Whether the class body loop must skip member `m` (transformed by a jump).
    pub fn is_jumped_local_member(&self, m: DeclId) -> bool {
        self.jumped_local_members.contains(&(self.body_id, m))
    }

    /// `ReturnTypeCalculatorWithJump.resolveDeclaration` for a member of a local class whose
    /// body is being transformed: the member is transformed now, in the context of its class
    /// body, unless its type is known or being computed (then [`return_type`] gives the type or
    /// the recursion error). Unlike FIR (`implicitTypeOnly` designated transformer, then the
    /// class body transforms the member again without its resolved body), the member is
    /// transformed completely once and skipped by its class body.
    pub fn jump_to_local_class_member(&mut self, symbol: CallableSymbol) {
        self.jump_to_local_class_member_owning(symbol, symbol);
    }

    /// [`Self::jump_to_local_class_member`] for `symbol` declared by the local class member
    /// `member` (an explicit backing field is resolved with its property).
    pub fn jump_to_local_class_member_owning(&mut self, symbol: CallableSymbol, member: CallableSymbol) {
        if symbol.data().return_type.get().is_some() || is_computing(symbol) {
            return;
        }
        let Origin::Local { body, decl, .. } = member.data().origin else { return };
        if self.body_id != Some(body) {
            return;
        }
        let Some(entry) = self.local_class_members.get(&decl).filter(|e| e.body == self.body_id) else { return };
        let (member, class) = (entry.member, entry.class.clone());
        if let Some(super::LocalSymbol::Callable(m)) = self.local_symbol(member) {
            if is_computing(m) {
                return;
            }
        }
        if !self.jumped_local_members.insert((self.body_id, member)) {
            return;
        }
        let mut saved = (*class).clone();
        self.swap_local_class_body_context(&mut saved);
        let safe_call = self.containing_safe_call_expression.take();
        let contract = std::mem::replace(&mut self.inside_contract_description, false);
        let defer_getter = std::mem::replace(&mut self.defer_getter_return_type, false);
        let implicit_type_only = std::mem::replace(&mut self.implicit_type_only, false);
        self.transform_declaration(ktrs_sema::hir::DeclRef::Local(member));
        self.implicit_type_only = implicit_type_only;
        self.defer_getter_return_type = defer_getter;
        self.inside_contract_description = contract;
        self.containing_safe_call_expression = safe_call;
        self.swap_local_class_body_context(&mut saved);
    }

    fn swap_local_class_body_context(&mut self, c: &mut LocalClassBodyContext) {
        std::mem::swap(&mut self.context.regular, &mut c.regular);
        std::mem::swap(&mut self.context.containers, &mut c.containers);
        std::mem::swap(&mut self.context.containing_class_declarations, &mut c.containing_class_declarations);
        std::mem::swap(&mut self.context.type_parameter_scopes, &mut c.type_parameter_scopes);
        std::mem::swap(&mut self.calls.containing_declarations, &mut c.containing_declarations);
        std::mem::swap(&mut self.context.public_api_inline_function, &mut c.public_api_inline_function);
        std::mem::swap(&mut self.context.is_inside_assignment_rhs, &mut c.is_inside_assignment_rhs);
        std::mem::swap(&mut self.context.is_inside_annotation_context, &mut c.is_inside_annotation_context);
    }
}

// ------------------------------------------------------------------ approximation

fn approximator(t: &BodyResolver) -> ConeTypeApproximator<'static> {
    ConeTypeApproximator::new(t.ctx)
}

/// `approximateToSuperType(t, IntermediateApproximationToSupertypeAfterCompletionInK2)`.
pub fn approximate_to_super_type_intermediate(t: &BodyResolver, ty: TypeId) -> Option<TypeId> {
    approximator(t).approximate_to_super_type(ty, Conf::IntermediateApproximationToSupertypeAfterCompletionInK2)
}

/// `approximateToSubType(t, FinalApproximationAfterResolutionAndInference)`.
pub fn approximate_to_sub_type_final(t: &BodyResolver, ty: TypeId) -> Option<TypeId> {
    approximator(t).approximate_to_sub_type(ty, Conf::FinalApproximationAfterResolutionAndInference)
}

/// `approximateToSuperType(t, FinalApproximationAfterResolutionAndInference)` (exhaustiveness).
pub fn approximate_to_super_type_final_for_exhaustiveness(t: &BodyResolver, ty: TypeId) -> TypeId {
    approximator(t).approximate_to_super_type(ty, Conf::FinalApproximationAfterResolutionAndInference).unwrap_or(ty)
}

/// `shouldApproximateLocalTypesOfNonLocalDeclaration`.
fn should_approximate_local_types_of_non_local_declaration(visibility: Option<Visibility>, is_inline_function: bool) -> bool {
    match visibility {
        Some(Visibility::Public | Visibility::Protected | Visibility::Internal) => true,
        Some(Visibility::Private) => is_inline_function,
        _ => false,
    }
}

/// `ConeKotlinType.approximateDeclarationType` of the type of `declaration`
/// (`visibilityForApproximation`).
pub fn approximate_declaration_type(t: &BodyResolver, declaration: CallableSymbol, ty: TypeId, is_local: bool) -> TypeId {
    let (visibility, is_inline) = t.visibility_for_approximation(declaration);
    let conf = if is_local {
        Conf::LocalDeclaration
    } else if should_approximate_local_types_of_non_local_declaration(visibility, is_inline) {
        if t.supports(LanguageFeature::ApproximateLocalTypesInPublicDeclarations) {
            Conf::APPROXIMATE_LOCAL_AND_ANONYMOUS_TYPES
        } else {
            Conf::APPROXIMATE_ANONYMOUS_TYPES
        }
    } else {
        Conf::SAVE_ANONYMOUS_TYPES
    };
    let approximated = approximator(t).approximate_to_super_type(ty, conf).unwrap_or(ty);
    // `withoutEnhancedNullability`
    let attrs = approximated.attrs();
    if attrs.flags & attr_flags::ENHANCED_NULLABILITY != 0 {
        let mut a = attrs.clone();
        a.flags &= !attr_flags::ENHANCED_NULLABILITY;
        return approximated.with_attrs(a);
    }
    approximated
}

impl BodyResolver {
    /// `FirDeclaration.visibilityForApproximation(container)` of `declaration`, whose container
    /// is the innermost container other than the declaration itself (the file: `Public`; a
    /// regular class: its visibility; anything else: `Local`), and whether it is an inline
    /// function.
    fn visibility_for_approximation(&self, declaration: CallableSymbol) -> (Option<Visibility>, bool) {
        let status = declaration.data().status.get().copied();
        let is_inline = status.is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::INLINE));
        let container = self.context.containers.iter().rev().find(|c| !matches!(c, Container::Callable { symbol, .. } if *symbol == declaration));
        let container_visibility = match container {
            None | Some(Container::File) => Some(Visibility::Public),
            Some(Container::Class { symbol, is_anonymous_object: false, .. }) if !symbol.class_id().is_local() => symbol.data().status.get().map(|s| s.visibility),
            Some(_) => Some(Visibility::Local),
        };
        if container_visibility == Some(Visibility::Local) {
            return (Some(Visibility::Local), is_inline);
        }
        (status.map(|s| s.visibility), is_inline)
    }
}

// ------------------------------------------------------------------ helpers of the transformers

/// `isWrappedIntegerOperator` (`FirIntegerConstantOperatorScope`): integer literal operators are
/// produced by call resolution; `Some(is_unsigned)` when `symbol` is one.
pub fn wrapped_integer_operator(symbol: CallableSymbol) -> Option<bool> {
    if !crate::calls::integer_operators::is_wrapped_integer_operator(symbol) {
        return None;
    }
    Some(crate::calls::integer_operators::is_wrapped_integer_operator_for_unsigned_type(symbol))
}

/// `FirContractDescriptionOwner.contractDescription != null` for a resolved callee.
pub fn has_contract(t: &BodyResolver, symbol: CallableSymbol) -> bool {
    crate::contracts::has_contract_description(t.phase, symbol)
}

/// `computeRepresentativeTypeForBareType(type, originalType)` (bareTypes.kt): the type
/// arguments of a bare type in `is`/`as` taken from the checked expression's type.
pub fn compute_representative_type_for_bare_type(t: &BodyResolver, ty: TypeId, original: TypeId) -> Option<TypeId> {
    let expanded = t.fully_expanded_type(original.lower_bound_if_flexible());
    if expanded != original {
        return compute_representative_type_for_bare_type(t, ty, expanded);
    }
    let original = expanded;
    if let TypeKind::Intersection { types, .. } = original.kind() {
        let candidates: Vec<TypeId> = types.iter().filter_map(|x| compute_representative_type_for_bare_type(t, ty, *x)).collect();
        return candidates.iter().find(|c| !c.type_arguments().is_empty()).or(candidates.first()).copied();
    }
    if let Some(approximated) = ConeTypeApproximator::new(t.ctx).approximate_to_super_type(original, Conf::FinalApproximationAfterResolutionAndInference) {
        return compute_representative_type_for_bare_type(t, ty, approximated);
    }
    // `classLikeLookupTagIfAny` (not of a definitely-not-null type, a type parameter or an error).
    let original_class = original.class_id()?;
    let cast_class = t.r.class_like(t.session, ty.class_id()?)?;
    let params = &cast_class.data().type_parameters;
    let mut state = ktrs_sema::typesystem::checker::TypeCheckerState::new(t.ctx, true, false, false, ktrs_sema::typesystem::checker::NoHooks);
    let super_type_with_parameters = ktrs_sema::typesystem::checker::AbstractTypeChecker::find_corresponding_supertypes(
        &mut state,
        crate::member_scopes::default_type(cast_class),
        ktrs_sema::typesystem::context::TypeConstructor::Class(original_class),
    )
    .first()
    .copied()
    .filter(|s| matches!(s.kind(), TypeKind::Class { .. }))?;
    let super_type = if original.is_marked_nullable() { t.ctx.with_nullability(super_type_with_parameters, true) } else { super_type_with_parameters };
    let mut substitution = rustc_hash::FxHashMap::default();
    if !crate::checkers::type_compat::do_unify(t.ctx, Projection::Invariant(original), Projection::Invariant(super_type), params, &mut substitution) {
        return None;
    }
    let args = params.iter().map(|p| substitution.get(p).copied()).collect::<Option<ktrs_sema::types::Args>>()?;
    Some(TypeId::class(cast_class.class_id(), args, ty.is_marked_nullable()))
}

/// `arrayElementType()`: `Array<T>` → `T`, primitive arrays → the primitive type.
pub fn array_element_type(t: &BodyResolver, ty: TypeId) -> Option<TypeId> {
    let ty = t.fully_expanded_type(ty).lower_bound_if_flexible();
    let class = ty.class_id()?;
    let ids = standard_class_ids();
    if class == ids.array {
        return ty.type_arguments().first().and_then(|a| a.type_or_none());
    }
    // `elementTypeByPrimitiveArrayType`, then `elementTypeByUnsignedArrayType`
    // (`checkUnsignedArrays = true`).
    ids.primitive_array_type_by_element_type
        .iter()
        .chain(&ids.unsigned_array_type_by_element_type)
        .find(|(_, a)| **a == class)
        .map(|(e, _)| TypeId::class(*e, ktrs_sema::types::Args::new(), false))
}

/// What a lambda's signature is from its expected function type (`ResolvedLambdaAtom` parts
/// of `extractLambdaInfoFromFunctionType`).
pub struct LambdaInfo {
    pub receiver: Option<TypeId>,
    /// The types of the declared value parameters (the coerced first one excluded), or the
    /// expected parameter types when the lambda declares none (`it`).
    pub parameters: Vec<TypeId>,
    pub return_type: TypeId,
    pub kind: FunctionTypeKind,
    /// `coerceFirstParameterToExtensionReceiver`: `{ x: T -> }` is the `T.() -> V` expected.
    pub coerce_first_parameter_to_extension_receiver: bool,
}

/// `extractLambdaInfoFromFunctionType` without a call position
/// (`allowCoercionToExtensionReceiver = true`, `returnTypeVariable = null`).
pub fn extract_lambda_info_from_function_type(t: &BodyResolver, expected: TypeId, f: &AnonymousFunctionDecl) -> Option<LambdaInfo> {
    use crate::calls::stages::function_types as ft;
    let ctx = t.ctx;
    let ty = t.fully_expanded_type(expected).lower_bound_if_flexible();
    let class = ty.class_id()?;
    let kind = FunctionTypeKind::of_class_id(class)?;
    let kind = if kind.is_reflect_type() { kind.non_reflect_kind() } else { kind };
    let declared_receiver = f.receiver.as_ref().and_then(|r| t.arena.type_ref(r.type_ref).ty);
    let receiver = if f.is_lambda { ft::receiver_type(ctx, ty) } else { declared_receiver };
    let context_count = if f.is_lambda { ft::context_parameter_number(ty) } else { f.context_parameters.len() };
    let including_receiver = ft::value_parameter_types_including_receiver(ctx, ty);
    let is_extension = ctx.is_extension_function_type(ty);
    let to_drop = usize::from(receiver.is_some() && is_extension) + context_count;
    let expected_parameters: Vec<TypeId> = including_receiver.iter().skip(to_drop).map(|t| ft::remove_parameter_name_annotation(*t)).collect();
    let declared: Vec<(ktrs_sema::name::Name, Option<TypeId>)> = f
        .value_parameters
        .iter()
        .map(|p| {
            let d = t.arena.decl(*p);
            let ty = match &d.kind {
                DeclKind::ValueParameter(vp) => t.arena.type_ref(vp.type_ref).ty,
                _ => None,
            };
            (d.name, ty)
        })
        .collect();
    let mut coerce = false;
    let parameters = if f.is_lambda && !f.has_explicit_parameter_list && expected_parameters.len() < 2 {
        expected_parameters
    } else {
        if f.is_lambda && is_extension && including_receiver.len() == declared.len() {
            // Before 2.4 only when the first declared parameter type is the extension receiver type.
            if t.supports(LanguageFeature::LexicographicVariableReadinessCalculation) || declared.first().and_then(|d| d.1) == including_receiver.first().copied() {
                coerce = true;
            }
        }
        declared[usize::from(coerce)..]
            .iter()
            .enumerate()
            .map(|(i, (name, declared))| {
                declared
                    .or_else(|| expected_parameters.get(i).copied())
                    .unwrap_or_else(|| TypeId::error(ErrorKind::CannotInferValueParameterType { parameter: Some(*name), top_level_lambda: false }))
            })
            .collect()
    };
    Some(LambdaInfo { receiver, parameters, return_type: ft::return_type(ctx, ty), kind, coerce_first_parameter_to_extension_receiver: coerce })
}

/// `RECURSIVE` / `TYPECHECKER_HAS_RUN_INTO_RECURSIVE_PROBLEM` cone diagnostic for an error type
/// created by recursion detection.
pub fn recursion_diagnostic() -> ConeDiagnostic {
    ConeDiagnostic::simple("Recursive implicit type", DiagnosticKind::RecursionInImplicitTypes)
}

#[allow(unused)]
fn _unused(_: ClassSymbol, _: Modality) {}
