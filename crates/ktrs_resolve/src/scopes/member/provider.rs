//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/FirKotlinScopeProvider.kt,
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/ScopeUtils.kt (`scope(...)`),
//! .../scopes/impl/FirScopeWithCallableCopyReturnTypeUpdater.kt and the non-deep
//! `lookupSuperTypes` / `createSubstitutionForScope` of .../resolve/SupertypeUtils.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Entry points for call resolution (tower levels):
//! - [`ScopeSession::type_scope`]: `ConeKotlinType.scope(useSiteSession, scopeSession,
//!   callableCopyTypeCalculator, requiredMembersPhase)` for any receiver type (class, type
//!   parameter, flexible, DNN, intersection, captured);
//! - [`ScopeSession::unsubstituted_scope`]: `FirClass.unsubstitutedScope` (use-site member scope);
//! - [`ScopeSession::scope_for_class`] / [`ScopeSession::scope_for_supertype`]: substituted class
//!   scopes (`scopeForClass`, `scopeForSupertype`);
//! - [`ScopeSession::declared_member_scope`], [`ScopeSession::nested_classifier_scope`],
//!   [`ScopeSession::static_callable_member_scope`] (see `declared`).

use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SyntheticKind};
use ktrs_sema::typesystem::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration};
use ktrs_sema::types::{CaptureStatus, Projection, TypeId, TypeKind, TypeParamId, Variance};

use super::concurrent::{leak, leak_slice, ShardedMap};
use super::copy_type::{can_have_deferred_return_type_calculation, CallableCopyTypeCalculator};
use super::delegated::{DelegateField, DelegatedMemberScope};

/// Supertype indices of the delegate fields of local classes (`ClassDecl::delegate_fields` of a
/// body arena), registered when body resolution creates the class symbol.
static LOCAL_CLASS_DELEGATE_FIELDS: std::sync::LazyLock<ShardedMap<ClassSymbol, &'static [u32]>> = std::sync::LazyLock::new(ShardedMap::new);

/// Records the delegate fields of a local class (`class X : I by d` in a body).
pub fn register_local_class_delegate_fields(class: ClassSymbol, supertype_indices: Vec<u32>) {
    if !supertype_indices.is_empty() {
        LOCAL_CLASS_DELEGATE_FIELDS.insert_if_absent(class, leak_slice(supertype_indices));
    }
}
use super::intersection::TypeIntersectionScope;
use super::session::{ScopeSession, SubstitutionScopeKey};
use super::subst::ScopeSubstitutor;
use super::substitution::ClassSubstitutionScope;
use super::synthesized::ClassAnySynthesizedMemberScope;
use super::use_site::ClassUseSiteMemberScope;
use super::{
    class_is_expect, class_symbol_no_alias, default_type, empty_type_scope, regular_class_symbol, source_decl, type_context, ClassifierSymbol,
    ContainingNamesAwareScope, FirScope, NameSet, NamesAwareRef, ProcessorAction, ScopeEnv, ScopeRef, TypeScope,
};

/// Class-level facts with the raw (declared) status as fallback before STATUS.
fn class_flag(env: &dyn ScopeEnv, class: ClassSymbol, flag: u32, modifier: u64) -> bool {
    match class.data().status.get() {
        Some(st) => st.has(flag),
        None => source_decl(env, class.data().origin).is_some_and(|d| d.modifiers.has(modifier)),
    }
}

fn supertypes(class: ClassSymbol) -> &'static [TypeId] {
    match class.data().supertypes.get() {
        Some(s) => s,
        None => panic!("supertypes of {:?} are not resolved", class.class_id()),
    }
}

impl ScopeSession {
    /// `lookupSuperTypes(klass, lookupInterfaces, deep = false, substituteTypes = true)`: the
    /// declared supertypes, fully expanded (type aliases), only classes unless
    /// `lookup_interfaces`.
    pub fn lookup_super_types(&'static self, class: ClassSymbol, lookup_interfaces: bool) -> Vec<TypeId> {
        let ctx = type_context(self.env);
        supertypes(class)
            .iter()
            .map(|t| ctx.fully_expanded_type(*t))
            .filter(|t| lookup_interfaces || self.is_class_based_type(*t))
            .collect()
    }

    /// `isClassBasedType`.
    fn is_class_based_type(&self, t: TypeId) -> bool {
        if t.is_error() {
            return false;
        }
        let Some(symbol) = t.class_id().and_then(|c| class_symbol_no_alias(self.env, c)) else { return false };
        match symbol.data().like {
            ClassLikeKind::AnonymousObject => true,
            ClassLikeKind::Class(k) => k == ClassKind::Class,
            ClassLikeKind::TypeAlias => false,
        }
    }

    /// `FirClass.unsubstitutedScope` (`FirKotlinScopeProvider.getUseSiteMemberScope`).
    pub fn unsubstituted_scope(&'static self, class: ClassSymbol) -> ScopeRef {
        self.use_site.get_or_insert_with(class, || self.build_use_site_member_scope(class))
    }

    fn build_use_site_member_scope(&'static self, class: ClassSymbol) -> ScopeRef {
        // `FirJavaClass.scopeProvider` is `JavaScopeProvider`.
        if class.data().origin.is_java() {
            return crate::java::scopes::java_use_site_member_scope(self, class);
        }
        let env = self.env;
        let declared_scope: NamesAwareRef = self.declared_member_scope(class);
        // JVM source sessions decorate with `wrapScopeWithJvmMapped` (`FirJvmSessionFactory`), which
        // replaces `PlatformDependentFilteringScope`: JDK members of mapped built-ins, platform
        // dependent declarations filtered against the JDK class.
        let filtered: NamesAwareRef = crate::java::mapped::wrap_scope_with_jvm_mapped(self, class, declared_scope, true);
        let delegate_fields = self.delegate_fields(class);
        let possibly_delegated: NamesAwareRef = if delegate_fields.is_empty() { filtered } else { DelegatedMemberScope::new(self, class, filtered, delegate_fields) };

        let is_regular = matches!(class.data().like, ClassLikeKind::Class(_));
        let is_library = matches!(class.data().origin, Origin::Library { .. } | Origin::BuiltIns | Origin::Java { .. });
        let origin_for_synthetic_functions_from_any = if !is_regular || class_is_expect(env, class) || is_library {
            None
        } else if class_flag(env, class, sf::DATA, Modifiers::DATA) {
            Some(SyntheticKind::DataClassMember)
        } else if class_flag(env, class, sf::VALUE_CLASS, Modifiers::VALUE) || class_flag(env, class, sf::INLINE, Modifiers::INLINE) {
            // `isFullValueClass` needs `FullValueClasses` (disabled); rich errors are not ported.
            Some(SyntheticKind::InlineClassMember)
        } else {
            None
        };
        let declared_with_synthesized: NamesAwareRef = match origin_for_synthetic_functions_from_any {
            Some(origin) => ClassAnySynthesizedMemberScope::new(self, possibly_delegated, class, origin),
            None => possibly_delegated,
        };
        let scopes: Vec<ScopeRef> = self.lookup_super_types(class, true).into_iter().filter_map(|t| self.scope_for_supertype(t, class)).collect();
        ClassUseSiteMemberScope::new(self, class, scopes, declared_with_synthesized)
    }

    /// `klass.delegateFields` of a source class: (supertype index, delegated type).
    fn delegate_fields(&self, class: ClassSymbol) -> Vec<DelegateField> {
        let indices: Vec<u32> = match class.data().origin {
            // Local classes live in body arenas, which scopes cannot see.
            Origin::Local { .. } => LOCAL_CLASS_DELEGATE_FIELDS.get(&class).map(|i| i.to_vec()).unwrap_or_default(),
            origin => match source_decl(self.env, origin).map(|d| &d.kind) {
                Some(DeclKind::Class(c) | DeclKind::AnonymousObject(c)) => c.delegate_fields.iter().map(|(index, _)| *index).collect(),
                _ => Vec::new(),
            },
        };
        if indices.is_empty() {
            return Vec::new();
        }
        let supertypes = supertypes(class);
        indices
            .iter()
            .map(|index| match supertypes.get(*index as usize) {
                Some(t) => DelegateField { index: *index, delegated_type: *t },
                None => panic!("delegate field #{index} of {:?} has no supertype", class.class_id()),
            })
            .collect()
    }

    /// `ConeKotlinType.scopeForSupertype(useSiteSession, scopeSession, derivedClass)`.
    pub fn scope_for_supertype(&'static self, supertype: TypeId, derived_class: ClassSymbol) -> Option<ScopeRef> {
        if supertype.is_error() || !matches!(supertype.kind(), TypeKind::Class { .. }) {
            return None;
        }
        let symbol = regular_class_symbol(self.env, supertype.class_id()?)?;
        // `substitutorForSuperType` (raw supertypes: `ConeRawScopeSubstitutor`, Java facade).
        let substitutor = if is_raw_class_type(supertype) {
            ScopeSubstitutor::raw()
        } else if supertype.type_arguments().is_empty() {
            ScopeSubstitutor::EMPTY
        } else {
            self.substitutor_for_scope(symbol.data().type_parameters.as_ref(), supertype)
        };
        let derived_id = derived_class.class_id();
        Some(self.scope_for_class_impl(symbol, substitutor, true, derived_class, class_is_expect(self.env, derived_class) && is_regular(derived_class), derived_id))
    }

    /// `FirClass.scopeForClass(substitutor, useSiteSession, scopeSession, memberOwnerClass,
    /// memberOwnerLookupTag)`.
    pub fn scope_for_class(&'static self, class: ClassSymbol, substitutor: ScopeSubstitutor, member_owner: ClassId) -> ScopeRef {
        self.scope_for_class_impl(class, substitutor, false, class, false, member_owner)
    }

    /// `scopeForClassImpl`.
    fn scope_for_class_impl(
        &'static self,
        class: ClassSymbol,
        substitutor: ScopeSubstitutor,
        skip_private_members: bool,
        class_fir_dispatch_receiver: ClassSymbol,
        is_from_expect_class: bool,
        member_owner: ClassId,
    ) -> ScopeRef {
        let basic_scope = self.unsubstituted_scope(class);
        if substitutor.is_empty() {
            return basic_scope;
        }
        let ctx = type_context(self.env);
        let build = |substitutor: ScopeSubstitutor| -> ScopeRef {
            let dispatch_receiver_type = substitutor.substitute_or_self(ctx, default_type(class_fir_dispatch_receiver)).lower_bound_if_flexible();
            let origin = if class_fir_dispatch_receiver != class { SyntheticKind::FakeOverride } else { SyntheticKind::SubstitutionOverrideCallSite };
            ClassSubstitutionScope::new(self, basic_scope, substitutor, dispatch_receiver_type, skip_private_members, is_from_expect_class, member_owner, origin)
        };
        // Substitutors with captured types are cached too: a capture is fresh, but the dispatch
        // receiver type of a member of such a scope (`B<Captured(*)>`) is scoped again with the
        // same captured types, and gets the same scope with the same member copies
        // (`ConeSubstitutionScopeKey`).
        let key = SubstitutionScopeKey {
            class,
            dispatch_receiver_class: class_fir_dispatch_receiver.class_id(),
            is_from_expect_class,
            substitutor: substitutor.clone(),
            derived_class: member_owner,
        };
        self.substitution.get_or_insert_with(key, || build(substitutor))
    }

    /// `substitutorByMap(createSubstitutionForScope(typeParameters, type, session))`.
    pub fn substitutor_for_scope(&self, type_parameters: &[TypeParamId], t: TypeId) -> ScopeSubstitutor {
        ScopeSubstitutor::by_map(self.create_substitution_for_scope(type_parameters, t), false)
    }

    /// `createSubstitutionForScope`: the type arguments, captured (`FROM_EXPRESSION`), except
    /// for `out` parameters where `Out<out T>` is `Out<T>` and `Out<*>` is
    /// `Out<SubstitutedUpperBounds>`.
    pub fn create_substitution_for_scope(&self, type_parameters: &[TypeParamId], t: TypeId) -> SmallVec<[(TypeParamId, TypeId); 4]> {
        let ctx = type_context(self.env);
        let captured_or_type = ctx.capture_from_arguments(t, CaptureStatus::FromExpression).unwrap_or(t);
        let captured_type_arguments = captured_or_type.type_arguments();
        let original_arguments = t.type_arguments();
        let mut result: SmallVec<[(TypeParamId, TypeId); 4]> = SmallVec::new();
        for (index, type_parameter) in type_parameters.iter().enumerate() {
            let Some(captured) = captured_type_arguments.get(index) else { continue };
            let Some(captured) = captured.type_or_none() else {
                panic!("There should left no projections after capture conversion, but {captured:?} found at {index}")
            };
            let Some(original) = original_arguments.get(index) else { continue };
            let resulting = self.compute_non_trivial_type_argument_for_scope_substitutor(*type_parameter, *original, captured).unwrap_or(captured);
            result.push((*type_parameter, resulting));
        }
        result
    }

    /// `computeNonTrivialTypeArgumentForScopeSubstitutor` (`None`: use the captured argument).
    fn compute_non_trivial_type_argument_for_scope_substitutor(&self, type_parameter: TypeParamId, original: Projection, captured: TypeId) -> Option<TypeId> {
        // Contravariant parameters keep captured types (mostly in return types, approximated).
        if type_parameter.variance() != Variance::Out {
            return None;
        }
        match original {
            Projection::Out(t) => Some(t),
            Projection::Star => ConeTypeApproximator::new(type_context(self.env))
                .approximate_to_super_type(captured, TypeApproximatorConfiguration::FinalApproximationAfterResolutionAndInference),
            _ => None,
        }
    }

    /// `ConeKotlinType.scope(useSiteSession, scopeSession, callableCopyTypeCalculator,
    /// requiredMembersPhase)`.
    pub fn type_scope(&'static self, t: TypeId, calculator: CallableCopyTypeCalculator) -> Option<ScopeRef> {
        let scope = self.type_scope_impl(t)?;
        if calculator == CallableCopyTypeCalculator::DoNothing {
            return Some(scope);
        }
        Some(self.updaters.get_or_insert_with((super::scope_addr(scope), calculator), || leak(ScopeWithCallableCopyReturnTypeUpdater { ss: self, delegate: scope, calculator })))
    }

    fn type_scope_impl(&'static self, t: TypeId) -> Option<ScopeRef> {
        match t.kind() {
            TypeKind::Error { .. } => None,
            TypeKind::Class { .. } => self.class_scope(t),
            TypeKind::TypeParameter { param, .. } => Some(self.type_parameter_scope(*param)),
            // Raw types: the lower bound (its `ConeRawScopeSubstitutor` belongs to the Java facade).
            TypeKind::Flexible { lower, .. } => self.type_scope_impl(*lower),
            TypeKind::Dynamic { .. } => None,
            TypeKind::Intersection { types, .. } => Some(self.intersection_type_scope(t, types)),
            TypeKind::DefinitelyNotNull { original } => self.type_scope_impl(*original),
            TypeKind::IntegerLiteral { lit, .. } => {
                assert!(lit.is_operator_result, "ILT should not be in receiver position");
                // `FirIntegerConstantOperatorScope` is not ported yet.
                None
            }
            TypeKind::Captured { constructor, .. } => {
                let supertypes = constructor.supertypes();
                let supertypes: SmallVec<[TypeId; 2]> =
                    if supertypes.is_empty() { smallvec::smallvec![ktrs_sema::typesystem::type_utils::standard_types().any] } else { supertypes.iter().copied().collect() };
                self.type_scope_impl(type_context(self.env).intersect_types(&supertypes))
            }
            TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } => None,
        }
    }

    /// `TYPE_PARAMETER_SCOPE_KEY`: the scope of the intersection of the bounds.
    pub fn type_parameter_scope(&'static self, param: TypeParamId) -> ScopeRef {
        self.type_parameter.get_or_insert_with(param, || {
            let intersection_type = type_context(self.env).intersect_types(param.bounds());
            self.type_scope_impl(intersection_type).unwrap_or_else(empty_type_scope)
        })
    }

    fn intersection_type_scope(&'static self, t: TypeId, types: &[TypeId]) -> ScopeRef {
        self.intersection_type.get_or_insert_with(t, || {
            let scopes: Vec<ScopeRef> = types.iter().filter_map(|x| self.type_scope_impl(*x)).collect();
            TypeIntersectionScope::prepare(self, &self.intersection_override_checker, scopes, t)
        })
    }

    /// `ConeClassLikeType.classScope`.
    fn class_scope(&'static self, t: TypeId) -> Option<ScopeRef> {
        if let Some(cached) = self.class_type.get(&t) {
            return cached;
        }
        let ctx = type_context(self.env);
        let fully_expanded_type = ctx.fully_expanded_type(t);
        let Some(class) = fully_expanded_type.class_id().and_then(|c| class_symbol_no_alias(self.env, c)) else {
            return self.class_type.insert_if_absent(t, None);
        };
        let substitutor = if is_raw_class_type(t) {
            ScopeSubstitutor::raw()
        } else {
            self.substitutor_for_scope(class.data().type_parameters.as_ref(), fully_expanded_type)
        };
        let captured = substitutor.has_captured_types();
        // `memberOwnerLookupTag = lookupTag` of the (unexpanded) type.
        let scope = self.scope_for_class(class, substitutor, t.class_id().expect("class-like type"));
        if captured {
            return Some(scope);
        }
        self.class_type.insert_if_absent(t, Some(scope))
    }
}

/// `attributes.contains(CompilerConeAttributes.RawType)` (the lower bound of a raw type).
fn is_raw_class_type(t: TypeId) -> bool {
    t.attrs().flags & ktrs_sema::types::attr_flags::RAW != 0
}

fn is_regular(c: ClassSymbol) -> bool {
    matches!(c.data().like, ClassLikeKind::Class(_))
}

/// `FirKotlinScopeProvider.PlatformDependentFilteringScope`: hides `@PlatformDependent`
/// functions (only `getOrDefault`, `remove`, `first`, `last` of `List`/`Map` are annotated).
pub struct PlatformDependentFilteringScope {
    declared_member_scope: NamesAwareRef,
}

fn is_not_platform_dependent(function: CallableSymbol) -> bool {
    let name = function.name().as_str();
    if !matches!(name, "getOrDefault" | "remove" | "first" | "last") {
        return true;
    }
    let platform_dependent = ClassId::top_level(FqName::parse("kotlin.internal"), Name::identifier("PlatformDependent"));
    !function.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == platform_dependent))
}

impl FirScope for PlatformDependentFilteringScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_functions_by_name(name, &mut |f| {
            if is_not_platform_dependent(f) {
                processor(f)
            }
        });
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_properties_by_name(name, processor);
    }
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.declared_member_scope.process_classifiers_by_name_with_substitution(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_declared_constructors(processor);
    }
    fn may_contain_name(&self, name: Name) -> bool {
        self.declared_member_scope.may_contain_name(name)
    }
}

impl ContainingNamesAwareScope for PlatformDependentFilteringScope {
    fn callable_names(&self) -> &NameSet {
        self.declared_member_scope.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.declared_member_scope.classifier_names()
    }
}

/// `FirScopeWithCallableCopyReturnTypeUpdater`: computes deferred return types of the callable
/// copies it hands out.
pub struct ScopeWithCallableCopyReturnTypeUpdater {
    ss: &'static ScopeSession,
    delegate: ScopeRef,
    calculator: CallableCopyTypeCalculator,
}

impl ScopeWithCallableCopyReturnTypeUpdater {
    fn update_return_type(&self, s: CallableSymbol) {
        if can_have_deferred_return_type_calculation(s) {
            self.calculator.compute_return_type(self.ss.env, s);
        }
    }
}

impl FirScope for ScopeWithCallableCopyReturnTypeUpdater {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.delegate.process_functions_by_name(name, &mut |s| {
            self.update_return_type(s);
            processor(s)
        });
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.delegate.process_properties_by_name(name, &mut |s| {
            self.update_return_type(s);
            processor(s)
        });
    }
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.delegate.process_classifiers_by_name_with_substitution(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.delegate.process_declared_constructors(processor);
    }
    fn may_contain_name(&self, name: Name) -> bool {
        self.delegate.may_contain_name(name)
    }
}

impl ContainingNamesAwareScope for ScopeWithCallableCopyReturnTypeUpdater {
    fn callable_names(&self) -> &NameSet {
        self.delegate.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.delegate.classifier_names()
    }
    fn has_definitely_no_static_members(&self) -> bool {
        self.delegate.has_definitely_no_static_members()
    }
}

impl TypeScope for ScopeWithCallableCopyReturnTypeUpdater {
    fn process_direct_overridden_functions_with_base_scope(&self, function: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.delegate.process_direct_overridden_functions_with_base_scope(function, &mut |s, scope| {
            self.update_return_type(s);
            processor(s, scope)
        })
    }
    fn process_direct_overridden_properties_with_base_scope(&self, property: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.delegate.process_direct_overridden_properties_with_base_scope(property, &mut |s, scope| {
            self.update_return_type(s);
            processor(s, scope)
        })
    }
    fn describe(&self) -> String {
        self.delegate.describe()
    }
}
