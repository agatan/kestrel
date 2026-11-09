//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/TypeVariableDependencyInformationProvider.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::typesystem::TypeConstructor;
use ktrs_sema::types::{TypeId, TypeVarId};

use crate::inference::model::storage::FxIndexSet;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::postponed::PostponedResolvedAtomMarker;

/// `TypeVariableDependencyInformationProvider`.
pub struct TypeVariableDependencyInformationProvider {
    outer_type_variables: Option<FxHashSet<TypeVarId>>,
    pcla_enhancements_in_21: bool,
    /// Not oriented edges: `A` has `UPPER(Function1<B, R>)` => A and B are related deeply.
    deep_type_variable_dependencies: FxHashMap<TypeVarId, FxIndexSet<TypeVarId>>,
    /// Not oriented edges: `A` has `UPPER(B)` => A and B are related shallowly.
    shallow_type_variable_dependencies: FxHashMap<TypeVarId, FxIndexSet<TypeVarId>>,
    /// Oriented edges.
    postpone_arguments_edges: FxHashMap<TypeVarId, FxIndexSet<TypeVarId>>,
    related_to_all_output_types: FxHashSet<TypeVarId>,
    related_to_top_level_type: FxHashSet<TypeVarId>,
    related_to_atoms_with_expected_type_as_static_receiver: FxHashSet<TypeVarId>,
    related_to_outer_type_variables: Option<FxHashSet<TypeVarId>>,
}

impl TypeVariableDependencyInformationProvider {
    pub fn new(
        c: &NewConstraintSystemImpl<'_>,
        postponed_kt_primitives: &[&dyn PostponedResolvedAtomMarker],
        top_level_type: Option<TypeId>,
    ) -> Self {
        let mut p = TypeVariableDependencyInformationProvider {
            outer_type_variables: c.outer_type_variables(),
            pcla_enhancements_in_21: c.components.features.pcla_enhancements_in_21,
            deep_type_variable_dependencies: FxHashMap::default(),
            shallow_type_variable_dependencies: FxHashMap::default(),
            postpone_arguments_edges: FxHashMap::default(),
            related_to_all_output_types: FxHashSet::default(),
            related_to_top_level_type: FxHashSet::default(),
            related_to_atoms_with_expected_type_as_static_receiver: FxHashSet::default(),
            related_to_outer_type_variables: None,
        };
        p.compute_constraint_edges(c);
        p.compute_postpone_arguments_edges(c, postponed_kt_primitives);
        p.compute_related_to_all_output_types(c, postponed_kt_primitives);
        p.compute_related_to_top_level_type(c, top_level_type);
        p.compute_related_to_atoms_with_expected_type_as_static_receiver(c, postponed_kt_primitives);
        p.compute_related_to_top_outer_type_variables();
        p
    }

    pub fn is_variable_related_to_top_level_type(&self, variable: TypeVarId) -> bool {
        self.related_to_top_level_type.contains(&variable)
    }

    pub fn is_related_to_atom_with_expected_type_as_static_receiver(&self, variable: TypeVarId) -> bool {
        self.related_to_atoms_with_expected_type_as_static_receiver.contains(&variable)
    }

    pub fn is_related_to_outer_type_variable(&self, variable: TypeVarId) -> bool {
        if self.pcla_enhancements_in_21 {
            self.related_to_outer_type_variables.as_ref().is_some_and(|s| s.contains(&variable))
        } else {
            self.old_is_related_to_outer_type_variable(variable)
        }
    }

    /// To be removed together with LV 2.0.
    fn old_is_related_to_outer_type_variable(&self, variable: TypeVarId) -> bool {
        let Some(outer) = &self.outer_type_variables else { return false };
        let Some(my_dependent) = self.get_deeply_dependent_variables(variable) else { return false };
        my_dependent.iter().any(|it| outer.contains(it))
    }

    pub fn is_variable_related_to_any_output_type(&self, variable: TypeVarId) -> bool {
        self.related_to_all_output_types.contains(&variable)
    }

    pub fn get_deeply_dependent_variables(&self, variable: TypeVarId) -> Option<&FxIndexSet<TypeVarId>> {
        self.deep_type_variable_dependencies.get(&variable)
    }

    pub fn get_shallowly_dependent_variables(&self, variable: TypeVarId) -> Option<&FxIndexSet<TypeVarId>> {
        self.shallow_type_variable_dependencies.get(&variable)
    }

    pub fn are_variables_dependent_shallowly(&self, a: TypeVarId, b: TypeVarId) -> bool {
        if a == b {
            return true;
        }
        let Some(shallow_dependencies) = self.shallow_type_variable_dependencies.get(&a) else { return false };
        shallow_dependencies.contains(&b) || self.shallow_type_variable_dependencies.values().any(|deps| deps.contains(&a) && deps.contains(&b))
    }

    fn compute_constraint_edges(&mut self, c: &NewConstraintSystemImpl<'_>) {
        let ctx = c.ctx();
        for variable_with_constraints in c.not_fixed_type_variables().values() {
            let from = variable_with_constraints.type_variable;
            for constraint in variable_with_constraints.constraints().borrow().iter() {
                let constraint_type_constructor = ctx.non_class_type_constructor(constraint.type_);
                for_all_my_type_variables(c, constraint.type_, |it| {
                    self.deep_type_variable_dependencies.entry(from).or_default().insert(it);
                    self.deep_type_variable_dependencies.entry(it).or_default().insert(from);
                });
                if let Some(to) = my_type_variable(c, constraint_type_constructor) {
                    self.shallow_type_variable_dependencies.entry(from).or_default().insert(to);
                    self.shallow_type_variable_dependencies.entry(to).or_default().insert(from);
                }
            }
        }
    }

    fn compute_postpone_arguments_edges(&mut self, c: &NewConstraintSystemImpl<'_>, postponed: &[&dyn PostponedResolvedAtomMarker]) {
        for argument in postponed {
            if argument.analyzed() {
                continue;
            }
            let Some(argument) = argument.as_function_like() else { continue };
            let Some(output_type) = argument.output_type() else { continue };
            let mut type_variables_in_output_type: Vec<TypeVarId> = Vec::new();
            for_all_my_type_variables(c, output_type, |it| {
                if !type_variables_in_output_type.contains(&it) {
                    type_variables_in_output_type.push(it)
                }
            });
            if type_variables_in_output_type.is_empty() {
                continue;
            }
            for input_type in argument.input_types() {
                for_all_my_type_variables(c, input_type, |from| {
                    for to in &type_variables_in_output_type {
                        self.postpone_arguments_edges.entry(from).or_default().insert(*to);
                    }
                });
            }
        }
    }

    fn compute_related_to_all_output_types(&mut self, c: &NewConstraintSystemImpl<'_>, postponed: &[&dyn PostponedResolvedAtomMarker]) {
        for argument in postponed {
            if argument.analyzed() {
                continue;
            }
            let Some(argument) = argument.as_function_like() else { continue };
            let Some(output_type) = argument.output_type() else { continue };
            let mut found = Vec::new();
            for_all_my_type_variables(c, output_type, |it| found.push(it));
            for it in found {
                let mut set = std::mem::take(&mut self.related_to_all_output_types);
                self.add_all_related_nodes(&mut set, it, false);
                self.related_to_all_output_types = set;
            }
        }
    }

    fn compute_related_to_top_level_type(&mut self, c: &NewConstraintSystemImpl<'_>, top_level_type: Option<TypeId>) {
        let Some(top_level_type) = top_level_type else { return };
        let mut found = Vec::new();
        for_all_my_type_variables(c, top_level_type, |it| found.push(it));
        let mut set = std::mem::take(&mut self.related_to_top_level_type);
        for it in found {
            self.add_all_related_nodes(&mut set, it, true);
        }
        self.related_to_top_level_type = set;
    }

    fn compute_related_to_atoms_with_expected_type_as_static_receiver(&mut self, c: &NewConstraintSystemImpl<'_>, postponed: &[&dyn PostponedResolvedAtomMarker]) {
        let ctx = c.ctx();
        let mut set = std::mem::take(&mut self.related_to_atoms_with_expected_type_as_static_receiver);
        for argument in postponed {
            if argument.analyzed() || !argument.is_expected_type_as_static_receiver() {
                continue;
            }
            let Some(expected_type) = argument.expected_type() else { continue };
            if let Some(v) = my_type_variable(c, ctx.type_constructor(expected_type)) {
                self.add_all_related_nodes(&mut set, v, true);
            }
        }
        self.related_to_atoms_with_expected_type_as_static_receiver = set;
    }

    fn compute_related_to_top_outer_type_variables(&mut self) {
        let Some(outer) = self.outer_type_variables.clone() else { return };
        let mut set = FxHashSet::default();
        for outer_type_variable in outer {
            self.add_all_related_nodes(&mut set, outer_type_variable, true);
        }
        self.related_to_outer_type_variables = Some(set);
    }

    /// `addAllRelatedNodes(to, node, includePostponedEdges)` (iterative; only the resulting set
    /// matters).
    fn add_all_related_nodes(&self, to: &mut FxHashSet<TypeVarId>, node: TypeVarId, include_postponed_edges: bool) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if !to.insert(n) {
                continue;
            }
            if let Some(edges) = self.deep_type_variable_dependencies.get(&n) {
                stack.extend(edges.iter().copied());
            }
            if include_postponed_edges {
                if let Some(edges) = self.postpone_arguments_edges.get(&n) {
                    stack.extend(edges.iter().copied());
                }
            }
        }
    }
}

/// `isMyTypeVariable(typeConstructor)`: a not fixed type variable of the system.
fn my_type_variable(c: &NewConstraintSystemImpl<'_>, tc: TypeConstructor) -> Option<TypeVarId> {
    match tc {
        TypeConstructor::TypeVariable(v) if c.not_fixed_type_variables().contains_key(&v) => Some(v),
        _ => None,
    }
}

/// `KotlinTypeMarker.forAllMyTypeVariables(action)`.
fn for_all_my_type_variables(c: &NewConstraintSystemImpl<'_>, t: TypeId, mut action: impl FnMut(TypeVarId)) {
    let ctx = c.ctx();
    ctx.contains(t, &mut |it| {
        if let Some(v) = my_type_variable(c, ctx.non_class_type_constructor(it)) {
            action(v);
        }
        false
    });
}
