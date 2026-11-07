//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/model/NewConstraintSystemImpl.kt,
//! .../inference/ConstraintSystemBuilder.kt (`ConstraintSystemOperation`, `ConstraintSystemBuilder`,
//! `runTransaction`, `add*ConstraintIfCompatible`, `is*ConstraintCompatible`) and
//! .../inference/NewConstraintSystem.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! Upstream `NewConstraintSystemImpl` implements a dozen contexts (`ConstraintSystemBuilder`,
//! `ConstraintInjector.Context`, `ResultTypeResolver.Context`, `VariableFixationFinder.Context`,
//! `ConstraintSystemCompletionContext`, ...). FIR only ever uses this one implementation, so the
//! components take `&mut NewConstraintSystemImpl` directly.

use std::cell::RefCell;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration as Conf;
use ktrs_sema::typesystem::empty_intersection::{compute_empty_intersection_type_kind, EmptyIntersectionTypeInfo};
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeTypeSubstitutorByTypeConstructor};
use ktrs_sema::typesystem::{TypeConstructor, TypeContext};
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use super::constraint::{ConstraintKind, InitialConstraintRef};
use super::position::{ConstraintPosition, ConstraintSystemError, IncorporationConstraintPosition};
use super::storage::{ForkPointBranchDescription, ForkPointData, ForkPointEntry, MutableConstraintStorage, MutableVariableWithConstraints};
use crate::inference::components::InferenceComponents;
use crate::inference::injector;
use crate::inference::utils::{self, contains_type_variable};

/// `NewConstraintSystemImpl.State`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Building,
    Transaction,
    Freezed,
    Completion,
}

/// `NewConstraintSystemImpl` (with `NewConstraintSystem`, `ConstraintSystemBuilder`,
/// `ConstraintSystemCompletionContext`).
pub struct NewConstraintSystemImpl<'a> {
    pub(crate) components: &'a InferenceComponents<'a>,
    storage: MutableConstraintStorage,
    state: State,
    type_variables_transaction: Vec<TypeVarId>,
    proper_types_cache: RefCell<FxHashSet<TypeId>>,
    not_proper_types_cache: RefCell<FxHashSet<TypeId>>,
    intersection_types_cache: RefCell<FxHashMap<Vec<TypeId>, Option<EmptyIntersectionTypeInfo>>>,
    /// Cached value that should be reset on each new constraint or fork point.
    has_contradiction_in_fork_points_cache: Option<bool>,
    /// See `VariableFixationFinder.Context.typeVariablesThatAreCountedAsProperTypes`.
    pub(crate) type_variables_that_are_counted_as_proper_types: Option<FxHashSet<TypeVarId>>,
    could_be_resolved_with_unrestricted_builder_inference: bool,
    pub(crate) at_completion_state: bool,
    pub(crate) allow_semi_fixation_to_other_type_variables: bool,
    /// `postponedComputationsAfterAllVariablesAreFixed`: the only computation is the
    /// `@OnlyInputTypes` check of a fixed variable.
    postponed_only_input_types_checks: Vec<(MutableVariableWithConstraints, TypeId)>,
}

/// `ConstraintSystemTransaction` (`TransactionState`).
pub struct ConstraintSystemTransaction {
    before_state: State,
    before_initial_constraint_count: usize,
    before_errors_count: usize,
    before_max_type_depth_from_initial_constraints: usize,
    before_type_variables_transaction_size: usize,
    before_constraint_count_by_variables: FxHashMap<TypeVarId, usize>,
    before_constraints_from_all_forks: usize,
    before_has_contradiction_in_fork_points_cache: Option<bool>,
}

impl<'a> NewConstraintSystemImpl<'a> {
    /// `InferenceComponents.createConstraintSystem()`.
    pub fn new(components: &'a InferenceComponents<'a>) -> Self {
        NewConstraintSystemImpl {
            components,
            storage: MutableConstraintStorage::default(),
            state: State::Building,
            type_variables_transaction: Vec::new(),
            proper_types_cache: RefCell::new(FxHashSet::default()),
            not_proper_types_cache: RefCell::new(FxHashSet::default()),
            intersection_types_cache: RefCell::new(FxHashMap::default()),
            has_contradiction_in_fork_points_cache: None,
            type_variables_that_are_counted_as_proper_types: None,
            could_be_resolved_with_unrestricted_builder_inference: false,
            at_completion_state: false,
            allow_semi_fixation_to_other_type_variables: false,
            postponed_only_input_types_checks: Vec::new(),
        }
    }

    #[inline]
    pub fn ctx(&self) -> TypeContext<'a> {
        self.components.ctx
    }

    #[inline]
    fn check_state(&self, allowed: &[State]) {
        debug_assert!(allowed.contains(&self.state), "State {:?} is not allowed. AllowedStates: {:?}", self.state, allowed);
    }

    /// `withTypeVariablesThatAreCountedAsProperTypes(typeVariables, allowSemiFixationToOtherTypeVariables, block)`.
    pub fn with_type_variables_that_are_counted_as_proper_types<R>(
        &mut self,
        type_variables: FxHashSet<TypeVarId>,
        allow_semi_fixation_to_other_type_variables: bool,
        block: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.check_state(&[State::Building]);
        // Cleaning cache is necessary because temporarily we change the meaning of what does "proper type" mean
        self.proper_types_cache.borrow_mut().clear();
        self.not_proper_types_cache.borrow_mut().clear();
        let previous_allow_semi_fixation = self.allow_semi_fixation_to_other_type_variables;
        assert!(
            self.type_variables_that_are_counted_as_proper_types.is_none(),
            "Currently there should be no nested withTypeVariablesThatAreCountedAsProperTypes calls"
        );
        self.type_variables_that_are_counted_as_proper_types = Some(type_variables);
        self.allow_semi_fixation_to_other_type_variables = allow_semi_fixation_to_other_type_variables;

        let result = block(self);

        self.allow_semi_fixation_to_other_type_variables = previous_allow_semi_fixation;
        self.type_variables_that_are_counted_as_proper_types = None;
        self.proper_types_cache.borrow_mut().clear();
        self.not_proper_types_cache.borrow_mut().clear();
        result
    }

    /// `errors`.
    pub fn errors(&self) -> &[Rc<ConstraintSystemError>] {
        &self.storage.errors
    }

    /// `asReadOnlyStorage()`: the system must not be mutated through the builder afterwards.
    pub fn as_read_only_storage(&mut self) -> &MutableConstraintStorage {
        self.check_state(&[State::Building, State::Freezed]);
        if self.components.features.consider_fork_points_when_checking_contradictions && self.are_there_contradictions_in_forks() {
            // If there are contradictions already, we might apply all the forks because CS is anyway already failed
            self.resolve_fork_points_constraints();
        }
        self.state = State::Freezed;
        &self.storage
    }

    /// `asConstraintSystemCompleterContext()`.
    pub fn as_constraint_system_completer_context(&mut self) -> &mut Self {
        self.check_state(&[State::Building]);
        self.at_completion_state = true;
        self
    }

    // ------------------------------------------------------------- ConstraintSystemOperation

    /// `registerVariable(variable)`.
    pub fn register_variable(&mut self, variable: TypeVarId) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        self.transaction_register_variable(variable);
        if !self.storage.all_type_variables.insert(variable) {
            panic!("Type variable already registered: {}", variable.data().debug_name.as_str());
        }
        self.not_proper_types_cache.borrow_mut().clear();
        self.storage.not_fixed_type_variables.insert(variable, MutableVariableWithConstraints::new(variable));
    }

    /// `registerTypeVariableIfNotPresent(typeVariable)` (InferenceUtils.kt).
    pub fn register_type_variable_if_not_present(&mut self, variable: TypeVarId) {
        if !self.storage.all_type_variables.contains(&variable) {
            self.register_variable(variable);
        }
    }

    pub fn mark_postponed_variable(&mut self, variable: TypeVarId) {
        self.storage.postponed_type_variables.push(variable);
    }

    pub fn mark_could_be_resolved_with_unrestricted_builder_inference(&mut self) {
        self.could_be_resolved_with_unrestricted_builder_inference = true;
    }

    pub fn could_be_resolved_with_unrestricted_builder_inference(&self) -> bool {
        self.could_be_resolved_with_unrestricted_builder_inference
    }

    pub fn unmark_postponed_variable(&mut self, variable: TypeVarId) {
        if let Some(i) = self.storage.postponed_type_variables.iter().position(|v| *v == variable) {
            self.storage.postponed_type_variables.remove(i);
        }
    }

    pub fn remove_postponed_variables(&mut self) {
        self.storage.postponed_type_variables.clear();
    }

    /// `substituteFixedVariables(substitutor)`.
    pub fn substitute_fixed_variables(&mut self, substitutor: &dyn ConeSubstitutor) {
        let ctx = self.ctx();
        for t in self.storage.fixed_type_variables.values_mut() {
            *t = substitutor.substitute_or_self(ctx, *t);
        }
    }

    pub fn put_built_functional_expected_type_for_postponed_argument_by_path(
        &mut self,
        top_level_variable: TypeVarId,
        path_to_expected_type: Vec<(TypeConstructor, usize)>,
        built_functional_type: TypeId,
    ) {
        self.storage
            .built_functional_types_for_postponed_arguments_by_top_level_type_variables
            .insert((top_level_variable, path_to_expected_type), built_functional_type);
    }

    pub fn put_built_functional_expected_type_for_postponed_argument(&mut self, expected_type_variable: TypeVarId, built_functional_type: TypeId) {
        self.storage.built_functional_types_for_postponed_arguments_by_expected_type_variables.insert(expected_type_variable, built_functional_type);
    }

    pub fn get_built_functional_expected_type_for_postponed_argument_by_path(
        &self,
        top_level_variable: TypeVarId,
        path_to_expected_type: &[(TypeConstructor, usize)],
    ) -> Option<TypeId> {
        self.storage
            .built_functional_types_for_postponed_arguments_by_top_level_type_variables
            .get(&(top_level_variable, path_to_expected_type.to_vec()))
            .copied()
    }

    pub fn get_built_functional_expected_type_for_postponed_argument(&self, expected_type_variable: TypeVarId) -> Option<TypeId> {
        self.storage.built_functional_types_for_postponed_arguments_by_expected_type_variables.get(&expected_type_variable).copied()
    }

    /// `addSubtypeConstraint(lowerType, upperType, position)`.
    pub fn add_subtype_constraint(&mut self, lower_type: TypeId, upper_type: TypeId, position: ConstraintPosition) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        injector::add_initial_subtype_constraint(self, lower_type, upper_type, position);
    }

    /// `addEqualityConstraint(a, b, position)`.
    pub fn add_equality_constraint(&mut self, a: TypeId, b: TypeId, position: ConstraintPosition) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        injector::add_initial_equality_constraint(self, a, b, position);
    }

    // ------------------------------------------------------------- transactions

    fn transaction_register_variable(&mut self, variable: TypeVarId) {
        if self.state != State::Transaction {
            return;
        }
        if self.storage.all_type_variables.contains(&variable) {
            return;
        }
        self.type_variables_transaction.push(variable);
    }

    /// `prepareTransaction()`.
    pub fn prepare_transaction(&mut self) -> ConstraintSystemTransaction {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        let t = ConstraintSystemTransaction {
            before_state: self.state,
            before_initial_constraint_count: self.storage.initial_constraints.len(),
            before_errors_count: self.storage.errors.len(),
            before_max_type_depth_from_initial_constraints: self.storage.max_type_depth_from_initial_constraints,
            before_type_variables_transaction_size: self.type_variables_transaction.len(),
            before_constraint_count_by_variables: self.storage.not_fixed_type_variables.iter().map(|(k, v)| (*k, v.raw_constraints_count())).collect(),
            before_constraints_from_all_forks: self.storage.constraints_from_all_fork_points.len(),
            before_has_contradiction_in_fork_points_cache: self.has_contradiction_in_fork_points_cache,
        };
        self.state = State::Transaction;
        t
    }

    /// `ConstraintSystemTransaction.closeTransaction()`.
    pub fn close_transaction(&mut self, t: ConstraintSystemTransaction) {
        self.check_state(&[State::Transaction]);
        self.type_variables_transaction.truncate(t.before_type_variables_transaction_size);
        self.state = t.before_state;
    }

    /// `ConstraintSystemTransaction.rollbackTransaction()`.
    pub fn rollback_transaction(&mut self, t: ConstraintSystemTransaction) {
        for added in &self.type_variables_transaction[t.before_type_variables_transaction_size..] {
            self.storage.all_type_variables.shift_remove(added);
            self.storage.not_fixed_type_variables.shift_remove(added);
        }
        self.storage.max_type_depth_from_initial_constraints = t.before_max_type_depth_from_initial_constraints;
        self.storage.errors.truncate(t.before_errors_count);
        self.storage.constraints_from_all_fork_points.truncate(t.before_constraints_from_all_forks);

        for variable_with_constraint in self.storage.not_fixed_type_variables.values_mut() {
            if let Some(since) = t.before_constraint_count_by_variables.get(&variable_with_constraint.type_variable) {
                variable_with_constraint.remove_last_constraints(*since);
            }
        }
        // remove constraints from storage.initialConstraints
        self.storage.initial_constraints.truncate(t.before_initial_constraint_count);

        self.has_contradiction_in_fork_points_cache = t.before_has_contradiction_in_fork_points_cache;

        self.check_state(&[State::Transaction]);
        self.type_variables_transaction.truncate(t.before_type_variables_transaction_size);
        self.state = t.before_state;
    }

    /// `runTransaction { ... }`: if `run_operations` returns true, the operations are kept.
    pub fn run_transaction(&mut self, run_operations: impl FnOnce(&mut Self) -> bool) -> bool {
        let transaction_state = self.prepare_transaction();
        if run_operations(self) {
            self.close_transaction(transaction_state);
            return true;
        }
        self.rollback_transaction(transaction_state);
        false
    }

    fn add_constraint_if_compatible(&mut self, lower_type: TypeId, upper_type: TypeId, position: ConstraintPosition, kind: ConstraintKind) -> bool {
        self.run_transaction(|s| {
            if !s.has_contradiction() {
                match kind {
                    ConstraintKind::Lower => s.add_subtype_constraint(lower_type, upper_type, position),
                    ConstraintKind::Upper => s.add_subtype_constraint(upper_type, lower_type, position),
                    ConstraintKind::Equality => s.add_equality_constraint(lower_type, upper_type, position),
                }
            }
            !s.has_contradiction()
        })
    }

    /// `addSubtypeConstraintIfCompatible(lowerType, upperType, position)`.
    pub fn add_subtype_constraint_if_compatible(&mut self, lower_type: TypeId, upper_type: TypeId, position: ConstraintPosition) -> bool {
        self.add_constraint_if_compatible(lower_type, upper_type, position, ConstraintKind::Lower)
    }

    /// `addEqualityConstraintIfCompatible(lowerType, upperType, position)`.
    pub fn add_equality_constraint_if_compatible(&mut self, lower_type: TypeId, upper_type: TypeId, position: ConstraintPosition) -> bool {
        self.add_constraint_if_compatible(lower_type, upper_type, position, ConstraintKind::Equality)
    }

    fn is_constraint_compatible(&mut self, lower_type: TypeId, upper_type: TypeId, kind: ConstraintKind) -> bool {
        let mut is_compatible = false;
        self.run_transaction(|s| {
            if !s.has_contradiction() {
                // the type of position is irrelevant since the constraint is always rolled back.
                let position = ConstraintPosition::SimpleConstraintSystem;
                match kind {
                    ConstraintKind::Lower => s.add_subtype_constraint(lower_type, upper_type, position),
                    ConstraintKind::Upper => s.add_subtype_constraint(upper_type, lower_type, position),
                    ConstraintKind::Equality => s.add_equality_constraint(lower_type, upper_type, position),
                }
            }
            is_compatible = !s.has_contradiction();
            false
        });
        is_compatible
    }

    /// `isSubtypeConstraintCompatible(lowerType, upperType)`.
    pub fn is_subtype_constraint_compatible(&mut self, lower_type: TypeId, upper_type: TypeId) -> bool {
        self.is_constraint_compatible(lower_type, upper_type, ConstraintKind::Lower)
    }

    /// `isEqualityConstraintCompatible(lowerType, upperType)`.
    pub fn is_equality_constraint_compatible(&mut self, lower_type: TypeId, upper_type: TypeId) -> bool {
        self.is_constraint_compatible(lower_type, upper_type, ConstraintKind::Equality)
    }

    /// `hasContradiction`: since 2.2 (ConsiderForkPointsWhenCheckingContradictions) at each
    /// check all forks must be resolvable too.
    pub fn has_contradiction(&mut self) -> bool {
        self.check_state(&[State::Freezed, State::Building, State::Completion, State::Transaction]);
        if self.storage.has_contradiction() {
            return true;
        }
        if !self.components.features.consider_fork_points_when_checking_contradictions {
            return false;
        }
        self.are_there_contradictions_in_forks()
    }

    // ------------------------------------------------------------- other systems

    /// `addOuterSystem(outerSystem)`.
    pub fn add_outer_system(&mut self, outer_system: &MutableConstraintStorage) {
        assert!(!self.storage.uses_outer_cs);
        self.storage.uses_outer_cs = true;
        self.storage.outer_system_variables_prefix_size = outer_system.all_type_variables.len();
        self.do_add_other_system(outer_system, false);
    }

    /// `setBaseSystem(baseSystem)`.
    pub fn set_base_system(&mut self, base_system: &MutableConstraintStorage) {
        assert!(self.storage.all_type_variables.is_empty());
        self.storage.uses_outer_cs = base_system.uses_outer_cs;
        self.storage.outer_system_variables_prefix_size = base_system.outer_system_variables_prefix_size;
        self.add_other_system(base_system);
    }

    /// `prepareForGlobalCompletion()`: no more separation of outer/inner variables.
    pub fn prepare_for_global_completion(&mut self) {
        self.storage.outer_system_variables_prefix_size = 0;
    }

    /// `addOtherSystem(otherSystem)`.
    pub fn add_other_system(&mut self, other_system: &MutableConstraintStorage) {
        if other_system.uses_outer_cs {
            assert!(
                !self.storage.uses_outer_cs || self.storage.outer_system_variables_prefix_size == other_system.outer_system_variables_prefix_size,
                "Expected to be {}, but {} found",
                other_system.outer_system_variables_prefix_size,
                self.storage.outer_system_variables_prefix_size
            );
        }
        self.do_add_other_system(other_system, false);
    }

    /// `mergeOtherSystem(otherSystem)` (unstable merge mode for overload resolution by lambda
    /// return type).
    pub fn merge_other_system(&mut self, other_system: &MutableConstraintStorage) {
        self.do_add_other_system(other_system, true);
    }

    /// `replaceContentWith(otherSystem)`: `other_system` must be a superset of this system.
    pub fn replace_content_with(&mut self, other_system: &MutableConstraintStorage) {
        // NB: `postponedTypeVariables` is always empty in K2/PCLA, thus no need to clear it
        self.storage.not_fixed_type_variables.clear();
        self.storage.type_variable_dependencies.clear();
        self.storage.initial_constraints.clear();
        self.storage.errors.clear();
        self.storage.constraints_from_all_fork_points.clear();
        debug_assert!(self.storage.all_type_variables.iter().all(|v| other_system.all_type_variables.contains(v)));
        self.do_add_other_system(other_system, false);
    }

    fn do_add_other_system(&mut self, other_system: &MutableConstraintStorage, merge_mode: bool) {
        if !other_system.all_type_variables.is_empty() {
            for v in other_system.all_type_variables.iter() {
                self.transaction_register_variable(*v);
            }
            self.storage.all_type_variables.extend(other_system.all_type_variables.iter().copied());
            self.not_proper_types_cache.borrow_mut().clear();
        }

        for (k, v) in other_system.approximator_caches.iter() {
            self.storage.approximator_caches.entry(*k).or_default().merge_from(v);
        }

        for (variable, constraints) in other_system.not_fixed_type_variables.iter() {
            let new = if !merge_mode {
                MutableVariableWithConstraints::copy_of(constraints)
            } else {
                match self.storage.not_fixed_type_variables.get(variable) {
                    Some(previous) => MutableVariableWithConstraints::merge_of(previous, constraints),
                    None => MutableVariableWithConstraints::copy_of(constraints),
                }
            };
            self.storage.not_fixed_type_variables.insert(*variable, new);
        }

        for (variable, variables_that_reference_given_one) in other_system.type_variable_dependencies.iter() {
            if !merge_mode || !self.storage.type_variable_dependencies.contains_key(variable) {
                self.storage.type_variable_dependencies.insert(*variable, variables_that_reference_given_one.clone());
            } else {
                self.storage.type_variable_dependencies.get_mut(variable).expect("present").extend(variables_that_reference_given_one.iter().copied());
            }
        }

        if merge_mode {
            add_all_distinct(&mut self.storage.initial_constraints, &other_system.initial_constraints);
            add_all_distinct(&mut self.storage.constraints_from_all_fork_points, &other_system.constraints_from_all_fork_points);
            add_all_distinct(&mut self.storage.errors, &other_system.errors);
        } else {
            self.storage.initial_constraints.extend(other_system.initial_constraints.iter().cloned());
            self.storage.constraints_from_all_fork_points.extend(other_system.constraints_from_all_fork_points.iter().cloned());
            self.storage.errors.extend(other_system.errors.iter().cloned());
        }

        self.storage.max_type_depth_from_initial_constraints =
            self.storage.max_type_depth_from_initial_constraints.max(other_system.max_type_depth_from_initial_constraints);
        self.storage.fixed_type_variables.extend(other_system.fixed_type_variables.iter().map(|(k, v)| (*k, *v)));
        // K1-only, so merge isn't important here
        self.storage.postponed_type_variables.extend(other_system.postponed_type_variables.iter().copied());

        self.has_contradiction_in_fork_points_cache = None;
    }

    // ------------------------------------------------------------- proper types

    /// `isProperType(type)`.
    pub fn is_proper_type(&self, t: TypeId) -> bool {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        if self.storage.all_type_variables.is_empty() {
            return true;
        }
        if self.not_proper_types_cache.borrow().contains(&t) {
            return false;
        }
        if self.proper_types_cache.borrow().contains(&t) {
            return true;
        }
        let result = self.is_proper_type_impl(t);
        if result {
            self.proper_types_cache.borrow_mut().insert(t);
        } else {
            self.not_proper_types_cache.borrow_mut().insert(t);
        }
        result
    }

    fn is_proper_type_impl(&self, t: TypeId) -> bool {
        let ctx = self.ctx();
        !ctx.contains(t, &mut |it| {
            let captured_type = ctx.as_rigid_type(it).and_then(|r| ctx.as_captured_type_unwrapping_dnn(r));
            let type_to_check = match captured_type {
                Some(cc) if ctx.capture_status(cc) == ktrs_sema::types::CaptureStatus::FromExpression => ctx.projection(cc).type_or_none(),
                _ => Some(it),
            };
            let Some(type_to_check) = type_to_check else { return false };
            let TypeConstructor::TypeVariable(v) = ctx.type_constructor(type_to_check) else { return false };
            if self.type_variables_that_are_counted_as_proper_types.as_ref().is_some_and(|s| s.contains(&v)) {
                return false;
            }
            self.storage.all_type_variables.contains(&v)
        })
    }

    /// `isTypeVariable(type)`.
    pub fn is_type_variable(&self, t: TypeId) -> bool {
        matches!(self.ctx().type_constructor(t), TypeConstructor::TypeVariable(v) if self.storage.not_fixed_type_variables.contains_key(&v))
    }

    /// `isPostponedTypeVariable(typeVariable)`.
    pub fn is_postponed_type_variable(&self, type_variable: TypeVarId) -> bool {
        self.storage.postponed_type_variables.contains(&type_variable)
    }

    // ------------------------------------------------------------- storage views

    pub fn all_type_variables(&self) -> &super::storage::FxIndexSet<TypeVarId> {
        &self.storage.all_type_variables
    }

    pub fn not_fixed_type_variables(&self) -> &super::storage::FxIndexMap<TypeVarId, MutableVariableWithConstraints> {
        &self.storage.not_fixed_type_variables
    }

    pub fn fixed_type_variables(&self) -> &super::storage::FxIndexMap<TypeVarId, TypeId> {
        &self.storage.fixed_type_variables
    }

    pub fn postponed_type_variables(&self) -> &[TypeVarId] {
        &self.storage.postponed_type_variables
    }

    pub fn outer_system_variables_prefix_size(&self) -> usize {
        self.storage.outer_system_variables_prefix_size
    }

    pub fn uses_outer_cs(&self) -> bool {
        self.storage.uses_outer_cs
    }

    /// `outerTypeVariables` (VariableFixationFinder.Context).
    pub fn outer_type_variables(&self) -> Option<FxHashSet<TypeVarId>> {
        let n = self.storage.outer_system_variables_prefix_size;
        if n > 0 {
            Some(self.storage.all_type_variables.iter().take(n).copied().collect())
        } else {
            None
        }
    }

    pub fn constraints_from_all_fork_points(&self) -> &[ForkPointEntry] {
        &self.storage.constraints_from_all_fork_points
    }

    /// `currentStorage()`.
    pub fn current_storage(&self) -> &MutableConstraintStorage {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        &self.storage
    }

    pub(crate) fn storage_mut(&mut self) -> &mut MutableConstraintStorage {
        &mut self.storage
    }

    pub(crate) fn storage(&self) -> &MutableConstraintStorage {
        &self.storage
    }

    /// `maxTypeDepthFromInitialConstraints` setter.
    pub(crate) fn update_max_type_depth_from_initial_constraints(&mut self, depth: usize) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        self.storage.max_type_depth_from_initial_constraints = self.storage.max_type_depth_from_initial_constraints.max(depth);
    }

    /// `addInitialConstraint(initialConstraint)`.
    pub(crate) fn add_initial_constraint(&mut self, initial_constraint: InitialConstraintRef) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        self.storage.initial_constraints.push(initial_constraint);
    }

    /// `addError(error)`.
    pub fn add_error(&mut self, error: ConstraintSystemError) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        self.storage.errors.push(Rc::new(error));
    }

    /// `onNewConstraintOrForkPoint()`.
    pub(crate) fn on_new_constraint_or_fork_point(&mut self) {
        self.has_contradiction_in_fork_points_cache = None;
    }

    /// `recordTypeVariableReferenceInConstraint(constraintOwner, referencedVariable)`.
    pub(crate) fn record_type_variable_reference_in_constraint(&mut self, constraint_owner: TypeVarId, referenced_variable: TypeVarId) {
        self.storage.type_variable_dependencies.entry(referenced_variable).or_default().insert(constraint_owner);
    }

    // ------------------------------------------------------------- fork points

    /// `resolveForkPointsConstraints()`: finds a solution consistent with some branch of each
    /// fork and applies it to the system immediately.
    pub fn resolve_fork_points_constraints(&mut self) {
        if self.storage.constraints_from_all_fork_points.is_empty() {
            return;
        }
        let all_fork_points_data = std::mem::take(&mut self.storage.constraints_from_all_fork_points);
        // There may be multiple fork points:
        // - One from subtyping A<Int> & A<T> <: A<Xv>
        // - Another one from B<String> & B<F> <: B<Yv>
        for entry in all_fork_points_data {
            let (position, fork_point_data) = &*entry;
            self.apply_the_best_branch_from_fork_point(fork_point_data, position);
        }
    }

    /// `areThereContradictionsInForks()`: pure, leaves the system as it was.
    pub fn are_there_contradictions_in_forks(&mut self) -> bool {
        // Before freezing, we guarantee to apply contradictions to the regular storage if there are any
        if self.state == State::Freezed {
            return false;
        }
        if self.storage.constraints_from_all_fork_points.is_empty() {
            return false;
        }
        if let Some(c) = self.has_contradiction_in_fork_points_cache {
            return c;
        }
        let all_fork_points_data = std::mem::take(&mut self.storage.constraints_from_all_fork_points);

        let mut is_there_any_unsuccessful = false;
        self.run_transaction(|s| {
            is_there_any_unsuccessful = all_fork_points_data.iter().any(|entry| {
                let (position, fork_point_data) = &**entry;
                !s.apply_the_best_branch_from_fork_point(fork_point_data, position)
            });
            false
        });

        self.storage.constraints_from_all_fork_points.extend(all_fork_points_data);
        self.has_contradiction_in_fork_points_cache = Some(is_there_any_unsuccessful);
        is_there_any_unsuccessful
    }

    /// Applies the first successful branch if there's any, otherwise the first branch.
    /// Returns whether there is a successful branch.
    fn apply_the_best_branch_from_fork_point(&mut self, fork_point_data: &ForkPointData, position: &IncorporationConstraintPosition) -> bool {
        let is_successful = fork_point_data.iter().any(|branch| {
            self.run_transaction(|s| {
                s.apply_fork_point_branch(branch, position);
                !s.storage.has_contradiction()
            })
        });
        if !is_successful {
            self.apply_fork_point_branch(&fork_point_data[0], position);
        }
        is_successful
    }

    fn apply_fork_point_branch(&mut self, branch: &ForkPointBranchDescription, position: &IncorporationConstraintPosition) {
        self.check_state(&[State::Building, State::Completion, State::Transaction]);
        injector::process_given_fork_point_branch_constraints(self, branch, position.clone());
        // Some new fork points constraints might be introduced, and we apply them immediately because we anyway at the
        // completion state (as we already started resolving them)
        self.resolve_fork_points_constraints();
    }

    // ------------------------------------------------------------- fixation

    /// `fixVariable(variable, resultType, position)`.
    pub fn fix_variable(&mut self, variable: TypeVarId, result_type: TypeId, position: ConstraintPosition) {
        self.check_state(&[State::Building, State::Completion]);
        debug_assert!(matches!(position, ConstraintPosition::FixVariable { .. }));

        self.check_inferred_empty_intersection(variable, result_type);

        let default_type = self.ctx().type_variable_default_type(variable);
        injector::add_initial_equality_constraint(self, default_type, result_type, position.clone());

        self.substitute_constraints_referring_type_variable_being_fixed(variable, result_type, &position);

        let variable_with_constraints = self
            .storage
            .not_fixed_type_variables
            .shift_remove(&variable)
            .unwrap_or_else(|| panic!("Seems that {} is being fixed second time", variable.data().debug_name.as_str()));

        if let Some(outer_variables) = self.outer_type_variables() {
            assert!(
                !outer_variables.contains(&variable),
                "Outer type variables are not assumed to be fixed during nested calls analysis, but {} is being fixed",
                variable.data().debug_name.as_str()
            );
        }

        // NOOP once EliminateSecondKindIncorporation is enabled
        self.remove_constraints_referring_type_variable_being_fixed(variable);

        self.storage.fixed_type_variables.insert(variable, result_type);

        self.postpone_only_input_types_check(variable_with_constraints, result_type);
        self.do_postponed_computations_if_all_variables_are_fixed();
    }

    fn remove_constraints_referring_type_variable_being_fixed(&mut self, variable: TypeVarId) {
        if self.components.features.eliminate_second_kind_incorporation {
            return;
        }
        let ctx = self.ctx();
        for other in self.storage.not_fixed_type_variables.values_mut() {
            other.remove_constraints(|c| contains_type_variable(ctx, c.type_, variable));
        }
    }

    /// Given a type variable T and its result type, replaces `F <: SomeOtherType<T>` with
    /// `F <: SomeOtherType<ResultType>` for all other variables (EliminateSecondKindIncorporation).
    fn substitute_constraints_referring_type_variable_being_fixed(&mut self, variable: TypeVarId, result_type: TypeId, position: &ConstraintPosition) {
        if !self.components.features.eliminate_second_kind_incorporation {
            return;
        }
        let ctx = self.ctx();
        let substitutor = ConeTypeSubstitutorByTypeConstructor::new(vec![(TypeConstructor::TypeVariable(variable), result_type)], false);

        let mut constraints_to_be_added = Vec::new();
        for (other_variable, other) in self.storage.not_fixed_type_variables.iter_mut() {
            if *other_variable == variable {
                continue;
            }
            for constraint in other.constraints_snapshot() {
                if let Some(new_constraint_type) = substitutor.substitute_or_null(ctx, constraint.type_) {
                    constraints_to_be_added.push((*other_variable, new_constraint_type, constraint));
                }
            }
            other.remove_constraints(|c| contains_type_variable(ctx, c.type_, variable));
        }

        if ctx.is_error(result_type) {
            return;
        }
        for (other_variable, new_constraint_type, existing_constraint) in constraints_to_be_added {
            injector::add_substituted_constraint_replacement_after_variable_fixation(self, other_variable, &existing_constraint, new_constraint_type, position.clone());
        }
    }

    /// `getEmptyIntersectionTypeKind(types)`.
    pub fn get_empty_intersection_type_kind(&self, types: &[TypeId]) -> Option<EmptyIntersectionTypeInfo> {
        if let Some(r) = self.intersection_types_cache.borrow().get(types) {
            return r.clone();
        }
        let r = compute_empty_intersection_type_kind(self.ctx(), types);
        self.intersection_types_cache.borrow_mut().insert(types.to_vec(), r.clone());
        r
    }

    fn check_inferred_empty_intersection(&mut self, variable: TypeVarId, result_type: TypeId) {
        let ctx = self.ctx();
        let tc = ctx.type_constructor(result_type);
        if !ctx.is_intersection(tc) {
            return;
        }
        let upper_types: Vec<TypeId> = ctx.supertypes(tc).to_vec();

        // Diagnostic with these incompatible types has already been reported at the resolution stage
        if upper_types.len() <= 1
            || self.storage.errors.iter().any(|e| matches!(&**e, ConstraintSystemError::InferredEmptyIntersection { incompatible_types, .. } if *incompatible_types == upper_types))
        {
            return;
        }
        let Some(info) = self.get_empty_intersection_type_kind(&upper_types) else { return };

        // Remove existing errors from the resolution stage because a completion stage error is always more precise
        self.storage.errors.retain(|e| !e.is_inferred_empty_intersection());

        self.add_error(ConstraintSystemError::InferredEmptyIntersection {
            is_error: info.kind.is_error(ctx),
            incompatible_types: upper_types,
            causing_types: info.casing_types.to_vec(),
            type_variable: variable,
            kind: info.kind,
        });
    }

    fn postpone_only_input_types_check(&mut self, variable_with_constraints: MutableVariableWithConstraints, result_type: TypeId) {
        if self.components.util.has_only_input_types_attribute(variable_with_constraints.type_variable) {
            self.postponed_only_input_types_checks.push((variable_with_constraints, result_type));
        }
    }

    fn do_postponed_computations_if_all_variables_are_fixed(&mut self) {
        if self.storage.not_fixed_type_variables.is_empty() {
            // Upstream runs the computations without removing them.
            let checks = std::mem::take(&mut self.postponed_only_input_types_checks);
            for (variable_with_constraints, result_type) in &checks {
                self.check_only_input_types_annotation(variable_with_constraints, *result_type);
            }
            self.postponed_only_input_types_checks = checks;
        }
    }

    fn substitute_and_approximate_if_necessary(&self, t: TypeId, substitutor: &ConeTypeSubstitutorByTypeConstructor, constraint_kind: ConstraintKind) -> TypeId {
        let ctx = self.ctx();
        let does_input_type_contain_other_variables = ctx.contains(t, &mut |it| matches!(ctx.type_constructor(it), TypeConstructor::TypeVariable(_)));
        let substituted_type = if does_input_type_contain_other_variables { substitutor.substitute_or_self(ctx, t) } else { t };
        // Approximation here is the same as ResultTypeResolver do
        let approximator = self.components.approximator;
        let approximated = match constraint_kind {
            ConstraintKind::Lower => approximator.approximate_to_super_type(substituted_type, Conf::InternalTypesApproximation),
            ConstraintKind::Upper => approximator.approximate_to_sub_type(substituted_type, Conf::InternalTypesApproximation),
            ConstraintKind::Equality => None,
        };
        approximated.unwrap_or(substituted_type)
    }

    fn check_only_input_types_annotation(&mut self, variable_with_constraints: &MutableVariableWithConstraints, result_type: TypeId) {
        let ctx = self.ctx();
        let substitutor = self.build_current_substitutor();
        let projected_input_call_types = variable_with_constraints.get_projected_input_call_types();
        let equal = |a: TypeId, b: TypeId| ktrs_sema::typesystem::AbstractTypeChecker::equal_types_ctx(ctx, a, b, true, false);
        let is_result_type_equal_some_input_type = projected_input_call_types.iter().any(|&(input_type, constraint_kind)| {
            let input_type_constructor = ctx.type_constructor(input_type);
            let other_result_type = self.substitute_and_approximate_if_necessary(input_type, &substitutor, constraint_kind);
            if equal(result_type, other_result_type) {
                return true;
            }
            if !ctx.is_intersection(input_type_constructor) {
                return false;
            }
            ctx.supertypes(input_type_constructor).iter().any(|it| {
                let component = self.substitute_and_approximate_if_necessary(*it, &substitutor, constraint_kind);
                equal(result_type, component)
            })
        });
        if !is_result_type_equal_some_input_type {
            self.add_error(ConstraintSystemError::OnlyInputTypesDiagnostic { type_variable: variable_with_constraints.type_variable });
        }
    }

    // ------------------------------------------------------------- completion context queries

    /// `canBeProper(type)`: the type contains no not fixed type variables.
    pub fn can_be_proper(&self, t: TypeId) -> bool {
        let ctx = self.ctx();
        !ctx.contains(t, &mut |it| matches!(ctx.type_constructor(it), TypeConstructor::TypeVariable(v) if self.storage.not_fixed_type_variables.contains_key(&v)))
    }

    /// `containsOnlyFixedOrPostponedVariables(type)`.
    pub fn contains_only_fixed_or_postponed_variables(&self, t: TypeId) -> bool {
        let ctx = self.ctx();
        !ctx.contains(t, &mut |it| match ctx.type_constructor(it) {
            TypeConstructor::TypeVariable(v) => {
                self.storage.not_fixed_type_variables.contains_key(&v) && !self.storage.postponed_type_variables.contains(&v)
            }
            _ => false,
        })
    }

    /// `containsOnlyFixedVariables(type)`.
    pub fn contains_only_fixed_variables(&self, t: TypeId) -> bool {
        self.can_be_proper(t)
    }

    /// `buildCurrentSubstitutor()`.
    pub fn build_current_substitutor(&self) -> ConeTypeSubstitutorByTypeConstructor {
        utils::build_current_substitutor(&self.storage, &[])
    }

    /// `buildCurrentSubstitutor(additionalBindings)`.
    pub fn build_current_substitutor_with(&self, additional_bindings: &[(TypeVarId, TypeId)]) -> ConeTypeSubstitutorByTypeConstructor {
        utils::build_current_substitutor(&self.storage, additional_bindings)
    }

    /// `buildNotFixedVariablesToStubTypesSubstitutor()`.
    pub fn build_not_fixed_variables_to_stub_types_substitutor(&self) -> ConeTypeSubstitutorByTypeConstructor {
        utils::build_not_fixed_variables_to_non_subtypable_types_substitutor(self.ctx(), &self.storage)
    }

    /// `isReified(variable)`.
    pub fn is_reified(&self, variable: TypeVarId) -> bool {
        self.components.util.is_reified(variable)
    }

    /// `hasUpperOrEqualUnitConstraint(type)`.
    pub fn has_upper_or_equal_unit_constraint(&self, t: TypeId) -> bool {
        let ctx = self.ctx();
        let TypeConstructor::TypeVariable(v) = ctx.type_constructor(t) else { return false };
        let Some(vwc) = self.storage.not_fixed_type_variables.get(&v) else { return false };
        let list = vwc.constraints();
        let r = list
            .borrow()
            .iter()
            .any(|it| (it.kind == ConstraintKind::Upper || it.kind == ConstraintKind::Equality) && !it.is_no_infer && ctx.is_unit(ctx.lower_bound_if_flexible(it.type_)));
        r
    }

    /// `removePostponedTypeVariablesFromConstraints(postponedTypeVariables)`.
    pub fn remove_postponed_type_variables_from_constraints(&mut self, postponed_type_variables: &FxHashSet<TypeVarId>) {
        let ctx = self.ctx();
        for vwc in self.storage.not_fixed_type_variables.values_mut() {
            vwc.remove_constraints(|constraint| {
                ctx.contains(constraint.type_, &mut |it| {
                    matches!(it.kind(), TypeKind::Stub { .. }) && postponed_type_variables.contains(&ctx.get_original_type_variable(it))
                })
            });
        }
    }
}

/// `addAllDistinct` (identity union, keeping first occurrences).
fn add_all_distinct<T>(this: &mut Vec<Rc<T>>, other: &[Rc<T>]) {
    for x in other {
        if !this.iter().any(|y| Rc::ptr_eq(x, y)) {
            this.push(x.clone());
        }
    }
}
