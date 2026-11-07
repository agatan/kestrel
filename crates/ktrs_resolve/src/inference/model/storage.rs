//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/model/MutableConstraintStorage.kt
//! and the `ConstraintStorage` interface of ConstraintStorage.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Upstream keys the maps by `TypeConstructorMarker`; a type variable's fresh constructor is
//! `TypeConstructor::TypeVariable(var)`, so the maps here are keyed by `TypeVarId` and keep
//! the upstream `LinkedHashMap`/`LinkedHashSet` iteration order (`IndexMap`/`IndexSet`).
//!
//! The constraint lists of a variable are shared `Rc<RefCell<Vec<_>>>` exactly like the
//! upstream `SmartList`s: the incorporator iterates a list by index while new constraints
//! may be appended to it (or the list may be replaced, in which case the old list stops
//! growing).

use std::cell::RefCell;
use std::hash::BuildHasherDefault;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHasher};
use smallvec::SmallVec;

use ktrs_sema::typesystem::approximator::TypeApproximatorCachesPerConfiguration;
use ktrs_sema::typesystem::{TypeConstructor, TypeContext};
use ktrs_sema::types::{TypeId, TypeKind, TypeVarId};

use super::constraint::{Constraint, ConstraintKind, ConstraintRef, InitialConstraintRef};
use super::position::{ConstraintSystemError, IncorporationConstraintPosition};
use crate::inference::utils::extract_all_containing_type_variables;

pub type FxIndexMap<K, V> = IndexMap<K, V, BuildHasherDefault<FxHasher>>;
pub type FxIndexSet<K> = IndexSet<K, BuildHasherDefault<FxHasher>>;

/// A shared constraint list (`SmartList<Constraint>` object).
pub type ConstraintList = Rc<RefCell<Vec<ConstraintRef>>>;

/// `ForkPointBranchDescription`: the constraints a fork point branch adds (a set).
pub type ForkPointBranchDescription = Vec<(TypeVarId, ConstraintRef)>;
/// `ForkPointData`: the branches of a fork point.
pub type ForkPointData = Vec<ForkPointBranchDescription>;
/// An element of `constraintsFromAllForkPoints` (shared: merged systems dedupe by identity).
pub type ForkPointEntry = Rc<(IncorporationConstraintPosition, ForkPointData)>;

/// `MutableVariableWithConstraints`.
pub struct MutableVariableWithConstraints {
    pub type_variable: TypeVarId,
    mutable_constraints: ConstraintList,
    /// `simplifiedConstraints`: `None` is `null` (recomputed on access); it may be the very
    /// same list as `mutable_constraints`.
    simplified_constraints: RefCell<Option<ConstraintList>>,
    /// `constraintsGroupedByContainedTypeVariables`.
    constraints_grouped_by_contained_type_variables: RefCell<Option<FxHashMap<TypeVarId, SmallVec<[ConstraintRef; 2]>>>>,
    /// `constraintsGroupedByTypeHashCode`.
    constraints_grouped_by_type_hash_code: RefCell<Option<FxHashMap<TypeId, SmallVec<[ConstraintRef; 2]>>>>,
}

impl MutableVariableWithConstraints {
    /// `MutableVariableWithConstraints(context, typeVariable)`.
    pub fn new(type_variable: TypeVarId) -> Self {
        Self::with_constraints(type_variable, Vec::new())
    }

    /// `MutableVariableWithConstraints(context, other)`: copies the simplified constraints.
    pub fn copy_of(other: &MutableVariableWithConstraints) -> Self {
        let constraints = other.constraints().borrow().clone();
        Self::with_constraints(other.type_variable, constraints)
    }

    /// `MutableVariableWithConstraints(context, first, second)` (merge mode): the identity
    /// union of both simplified constraint lists.
    pub fn merge_of(first: &MutableVariableWithConstraints, second: &MutableVariableWithConstraints) -> Self {
        assert!(first.type_variable == second.type_variable);
        let mut constraints = first.constraints().borrow().clone();
        for c in second.constraints().borrow().iter() {
            if !constraints.iter().any(|x| Rc::ptr_eq(x, c)) {
                constraints.push(c.clone());
            }
        }
        Self::with_constraints(first.type_variable, constraints)
    }

    fn with_constraints(type_variable: TypeVarId, constraints: Vec<ConstraintRef>) -> Self {
        let list: ConstraintList = Rc::new(RefCell::new(constraints));
        MutableVariableWithConstraints {
            type_variable,
            simplified_constraints: RefCell::new(Some(list.clone())),
            mutable_constraints: list,
            constraints_grouped_by_contained_type_variables: RefCell::new(None),
            constraints_grouped_by_type_hash_code: RefCell::new(None),
        }
    }

    /// `constraints`: the simplified constraint list.
    pub fn constraints(&self) -> ConstraintList {
        if let Some(l) = &*self.simplified_constraints.borrow() {
            return l.clone();
        }
        let simplified = Rc::new(RefCell::new(simplify_constraints(&self.mutable_constraints.borrow())));
        *self.simplified_constraints.borrow_mut() = Some(simplified.clone());
        simplified
    }

    /// A snapshot of `constraints` for read-only iteration.
    pub fn constraints_snapshot(&self) -> SmallVec<[ConstraintRef; 8]> {
        self.constraints().borrow().iter().cloned().collect()
    }

    /// `getProjectedInputCallTypes(utilContext)` (`unCapture` is the identity in K2).
    pub fn get_projected_input_call_types(&self) -> Vec<(TypeId, ConstraintKind)> {
        self.mutable_constraints
            .borrow()
            .iter()
            .filter(|c| c.position.from().is_only_input_type() || c.input_type_position_before_incorporation.is_some())
            .map(|c| (c.type_, c.kind))
            .collect()
    }

    fn clear_grouped_constraint_caches(&self) {
        *self.constraints_grouped_by_contained_type_variables.borrow_mut() = None;
        *self.constraints_grouped_by_type_hash_code.borrow_mut() = None;
    }

    /// `getConstraintsContainedSpecifiedTypeVariable(typeVariableConstructor)` (a snapshot of
    /// the cached group, as iterating the cached `SmartList` upstream).
    pub fn get_constraints_contained_specified_type_variable(&self, ctx: TypeContext<'_>, type_variable: TypeVarId) -> SmallVec<[ConstraintRef; 2]> {
        let mut cache = self.constraints_grouped_by_contained_type_variables.borrow_mut();
        let map = cache.get_or_insert_with(|| {
            let mut map: FxHashMap<TypeVarId, SmallVec<[ConstraintRef; 2]>> = FxHashMap::default();
            for constraint in self.constraints().borrow().iter() {
                for other in extract_all_containing_type_variables(ctx, constraint.type_) {
                    map.entry(other).or_default().push(constraint.clone());
                }
            }
            map
        });
        map.get(&type_variable).cloned().unwrap_or_default()
    }

    fn get_constraints_with_same_type_hash_code(&self, c: &Constraint) -> SmallVec<[ConstraintRef; 2]> {
        let mut cache = self.constraints_grouped_by_type_hash_code.borrow_mut();
        let map = cache.get_or_insert_with(|| {
            let mut map: FxHashMap<TypeId, SmallVec<[ConstraintRef; 2]>> = FxHashMap::default();
            for constraint in self.constraints().borrow().iter() {
                map.entry(constraint.type_hash_code).or_default().push(constraint.clone());
            }
            map
        });
        map.get(&c.type_hash_code).cloned().unwrap_or_default()
    }

    /// `rawConstraintsCount`.
    pub fn raw_constraints_count(&self) -> usize {
        self.mutable_constraints.borrow().len()
    }

    /// `addConstraint(constraint)`: returns the new actual constraint if it is new, otherwise
    /// the already existing not redundant constraint, and whether a constraint was added.
    pub fn add_constraint(&mut self, constraint: ConstraintRef) -> (ConstraintRef, bool) {
        let is_lower_and_flexible_type_with_def_not_null_lower_bound = is_lower_and_flexible_type_with_def_not_null_lower_bound(&constraint);

        for previous_constraint in self.get_constraints_with_same_type_hash_code(&constraint) {
            if previous_constraint.type_ == constraint.type_
                && previous_constraint.is_nullability_constraint == constraint.is_nullability_constraint
                && previous_constraint.is_no_infer == constraint.is_no_infer
            {
                if new_constraint_is_useless(&previous_constraint, &constraint) {
                    return (previous_constraint, false);
                }

                let is_matching_for_simplification = match previous_constraint.kind {
                    ConstraintKind::Lower => constraint.kind.is_upper(),
                    ConstraintKind::Upper => constraint.kind.is_lower(),
                    ConstraintKind::Equality => true,
                };
                if is_matching_for_simplification {
                    let actual_constraint = if constraint.kind != ConstraintKind::Equality {
                        let position = if !constraint.position.from().is_declared_upper_bound() {
                            constraint.position.clone()
                        } else {
                            previous_constraint.position.clone()
                        };
                        Rc::new(Constraint {
                            kind: ConstraintKind::Equality,
                            type_: constraint.type_,
                            position,
                            type_hash_code: constraint.type_hash_code,
                            derived_from: constraint.derived_from.clone(),
                            is_nullability_constraint: false,
                            is_no_infer: constraint.is_no_infer,
                            input_type_position_before_incorporation: None,
                            force_inflexibility_for_upper_type_at_direct_incorporation: false,
                        })
                    } else {
                        constraint.clone()
                    };
                    self.mutable_constraints.borrow_mut().push(actual_constraint.clone());
                    self.clear_grouped_constraint_caches();
                    *self.simplified_constraints.borrow_mut() = None;
                    return (actual_constraint, true);
                }
            }

            if is_lower_and_flexible_type_with_def_not_null_lower_bound
                && is_stronger_than_lower_and_flexible_type_with_def_not_null_lower_bound(&previous_constraint, &constraint)
            {
                return (previous_constraint, false);
            }
        }

        self.mutable_constraints.borrow_mut().push(constraint.clone());
        let simplified_is_alive = {
            let simplified = self.simplified_constraints.borrow();
            if let Some(s) = &*simplified {
                if !Rc::ptr_eq(s, &self.mutable_constraints) {
                    s.borrow_mut().push(constraint.clone());
                }
                true
            } else {
                false
            }
        };

        if simplified_is_alive && is_lower_and_flexible_type_with_def_not_null_lower_bound {
            self.clear_grouped_constraint_caches();
        } else {
            if let Some(map) = &mut *self.constraints_grouped_by_type_hash_code.borrow_mut() {
                map.entry(constraint.type_hash_code).or_default().push(constraint.clone());
            }
            *self.constraints_grouped_by_contained_type_variables.borrow_mut() = None;
        }

        (constraint, true)
    }

    /// `removeLastConstraints(sinceIndex)`: only for transactions in the constraint system.
    pub(crate) fn remove_last_constraints(&mut self, since_index: usize) {
        self.mutable_constraints.borrow_mut().truncate(since_index);
        let same = self.simplified_constraints.borrow().as_ref().is_some_and(|s| Rc::ptr_eq(s, &self.mutable_constraints));
        if !same {
            *self.simplified_constraints.borrow_mut() = None;
        }
        self.clear_grouped_constraint_caches();
    }

    /// `removeConstraints(shouldRemove)`: only when the constraint system is completing.
    pub(crate) fn remove_constraints(&mut self, mut should_remove: impl FnMut(&Constraint) -> bool) {
        self.mutable_constraints.borrow_mut().retain(|c| !should_remove(c));
        let same = self.simplified_constraints.borrow().as_ref().is_some_and(|s| Rc::ptr_eq(s, &self.mutable_constraints));
        if !same {
            *self.simplified_constraints.borrow_mut() = None;
        }
        self.clear_grouped_constraint_caches();
    }
}

impl std::fmt::Debug for MutableVariableWithConstraints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Constraints for {}", self.type_variable.data().debug_name.as_str())
    }
}

fn new_constraint_is_useless(old: &Constraint, new: &Constraint) -> bool {
    // Constraints from declared upper bound are quite special -- they aren't considered as a proper ones
    // In other words, user-defined constraints have "higher" priority and here we're trying not to loose them
    if old.position.from().is_declared_upper_bound() && !new.position.from().is_declared_upper_bound() {
        return false;
    }

    // We discriminate upper expected type constraints during finding a result type to fix variable (see ResultTypeResolver):
    // namely, we don't intersect the expected type with other upper constraints' types to prevent cases like this:
    //  fun <T : String> materialize(): T = null as T
    //  val bar: Int = materialize() // T is inferred into String & Int without discriminating upper expected type constraints
    // So here we shouldn't lose upper non-expected type constraints.
    if old.position.from().is_expected_type() && !new.position.from().is_expected_type() && old.kind.is_upper() && new.kind.is_upper() {
        return false;
    }

    if old.is_no_infer && !new.is_no_infer {
        return false;
    }

    match old.kind {
        ConstraintKind::Equality => true,
        ConstraintKind::Lower => new.kind.is_lower(),
        ConstraintKind::Upper => new.kind.is_upper(),
    }
}

fn is_dnn(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::DefinitelyNotNull { .. })
}

/// `Constraint.isLowerAndFlexibleTypeWithDefNotNullLowerBound()`.
fn is_lower_and_flexible_type_with_def_not_null_lower_bound(c: &Constraint) -> bool {
    c.kind == ConstraintKind::Lower && matches!(*c.type_.kind(), TypeKind::Flexible { lower, .. } if is_dnn(lower))
}

/// `Constraint.isStrongerThanLowerAndFlexibleTypeWithDefNotNullLowerBound(other)`.
fn is_stronger_than_lower_and_flexible_type_with_def_not_null_lower_bound(this: &ConstraintRef, other: &Constraint) -> bool {
    if std::ptr::eq(Rc::as_ptr(this), other) {
        return false;
    }
    if this.type_hash_code != other.type_hash_code || this.kind == ConstraintKind::Upper {
        return false;
    }
    let (TypeKind::Flexible { lower: this_lower, upper: this_upper }, TypeKind::Flexible { lower: other_lower, upper: other_upper }) =
        (this.type_.kind(), other.type_.kind())
    else {
        return false;
    };
    let TypeKind::DefinitelyNotNull { original } = other_lower.kind() else { return false };
    this_lower == original && this_upper == other_upper
}

fn simplify_constraints(list: &[ConstraintRef]) -> Vec<ConstraintRef> {
    simplify_equality_constraints(simplify_lower_constraints(list))
}

fn simplify_lower_constraints(list: &[ConstraintRef]) -> Vec<ConstraintRef> {
    let mut useful_constraints = Vec::with_capacity(list.len());
    for constraint in list {
        if !is_lower_and_flexible_type_with_def_not_null_lower_bound(constraint) {
            useful_constraints.push(constraint.clone());
            continue;
        }
        // Now we have to check that some constraint T!!.T? <: K is useless or not
        // If there is constraint T..T? <: K, then the original one (T!!.T?) is useless
        // This is so because CST(T..T?, T!!..T?) == CST(T..T?)
        let there_is_stronger_constraint = list.iter().any(|it| is_stronger_than_lower_and_flexible_type_with_def_not_null_lower_bound(it, constraint));
        if !there_is_stronger_constraint {
            useful_constraints.push(constraint.clone());
        }
    }
    useful_constraints
}

fn simplify_equality_constraints(list: Vec<ConstraintRef>) -> Vec<ConstraintRef> {
    if !list.iter().any(|c| c.kind == ConstraintKind::Equality) {
        return list;
    }
    let equality: SmallVec<[TypeId; 4]> = list.iter().filter(|c| c.kind == ConstraintKind::Equality).map(|c| c.type_).collect();
    list.into_iter().filter(|c| c.kind == ConstraintKind::Equality || !equality.contains(&c.type_)).collect()
}

/// `MutableConstraintStorage` (and the `ConstraintStorage` view of it).
pub struct MutableConstraintStorage {
    /// `allTypeVariables` (keys; the fresh type constructor of each variable).
    pub all_type_variables: FxIndexSet<TypeVarId>,
    pub not_fixed_type_variables: FxIndexMap<TypeVarId, MutableVariableWithConstraints>,
    /// For a type variable X as a key, the set of type variables that may have constraints
    /// referring to X (false positives are possible after rollbacks).
    pub type_variable_dependencies: FxIndexMap<TypeVarId, FxIndexSet<TypeVarId>>,
    pub initial_constraints: Vec<InitialConstraintRef>,
    pub max_type_depth_from_initial_constraints: usize,
    pub errors: Vec<Rc<ConstraintSystemError>>,
    pub fixed_type_variables: FxIndexMap<TypeVarId, TypeId>,
    pub postponed_type_variables: Vec<TypeVarId>,
    pub built_functional_types_for_postponed_arguments_by_top_level_type_variables: FxIndexMap<(TypeVarId, Vec<(TypeConstructor, usize)>), TypeId>,
    pub built_functional_types_for_postponed_arguments_by_expected_type_variables: FxIndexMap<TypeVarId, TypeId>,
    pub constraints_from_all_fork_points: Vec<ForkPointEntry>,
    /// See upstream: the first `outer_system_variables_prefix_size` variables of
    /// `all_type_variables` belong to the outer constraint system (PCLA, delegates).
    pub outer_system_variables_prefix_size: usize,
    pub uses_outer_cs: bool,
    pub approximator_caches: TypeApproximatorCachesPerConfiguration,
}

impl Default for MutableConstraintStorage {
    fn default() -> Self {
        MutableConstraintStorage {
            all_type_variables: FxIndexSet::default(),
            not_fixed_type_variables: FxIndexMap::default(),
            type_variable_dependencies: FxIndexMap::default(),
            initial_constraints: Vec::new(),
            max_type_depth_from_initial_constraints: 1,
            errors: Vec::new(),
            fixed_type_variables: FxIndexMap::default(),
            postponed_type_variables: Vec::new(),
            built_functional_types_for_postponed_arguments_by_top_level_type_variables: FxIndexMap::default(),
            built_functional_types_for_postponed_arguments_by_expected_type_variables: FxIndexMap::default(),
            constraints_from_all_fork_points: Vec::new(),
            outer_system_variables_prefix_size: 0,
            uses_outer_cs: false,
            approximator_caches: TypeApproximatorCachesPerConfiguration::default(),
        }
    }
}

impl MutableConstraintStorage {
    /// `ConstraintStorage.Empty`.
    pub fn empty() -> Self {
        Self::default()
    }

    /// `hasContradiction`.
    pub fn has_contradiction(&self) -> bool {
        self.errors.iter().any(|e| !e.applicability().is_success())
    }
}
