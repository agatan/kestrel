//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/Flow.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `Flow` is the read-only view shared by `PersistentFlow` (an `Arc`, compared by identity like
//! upstream) and `MutableFlow` (owned; its maps are uniquely owned after the first write, which
//! makes them the `PersistentMap.Builder`s of upstream).

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use super::host::{DfaHost, ExprRef};
use super::pmap::{PMap, PSet, PVec};
use super::statements::{Implication, TypeStatement};
use super::variables::{DataFlowVariable, RealVariable};

#[derive(Clone, Default)]
pub struct Flow {
    previous_flow: Option<PersistentFlow>,
    level: u32,
    pub(crate) approved_type_statements: PMap<DataFlowVariable, TypeStatement>,
    pub(crate) implications: PMap<DataFlowVariable, PVec<Implication>>,
    /// RealVariable describes a storage in memory; a pair of RealVariable with its assignment
    /// index at a particular execution point forms an SSA value.
    pub(crate) assignment_index: PMap<RealVariable, i32>,
    /// Alias equivalence sets: `direct_alias_map` maps each member to its representative,
    /// `backwards_alias_map` the representative to the rest of the set.
    pub(crate) direct_alias_map: PMap<RealVariable, RealVariable>,
    pub(crate) backwards_alias_map: PMap<RealVariable, PVec<RealVariable>>,
    pub(crate) one_way_alias_map: PMap<RealVariable, PVec<RealVariable>>,
    pub(crate) real_variables: PMap<RealVariable, RealVariable>,
    pub(crate) member_variables: PMap<RealVariable, PSet<RealVariable>>,
}

impl Drop for Flow {
    /// Flows form long `previous_flow` chains (one link per CFG node): drop them iteratively.
    fn drop(&mut self) {
        let mut next = self.previous_flow.take();
        while let Some(p) = next {
            next = match Arc::try_unwrap(p.0) {
                Ok(mut f) => f.previous_flow.take(),
                Err(_) => None,
            };
        }
    }
}

/// `PersistentFlow`.
#[derive(Clone)]
pub struct PersistentFlow(Arc<Flow>);

impl Deref for PersistentFlow {
    type Target = Flow;
    fn deref(&self) -> &Flow {
        &self.0
    }
}

impl PartialEq for PersistentFlow {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PersistentFlow {}

/// `MutableFlow`.
#[derive(Default)]
pub struct MutableFlow(Flow);

impl Deref for MutableFlow {
    type Target = Flow;
    fn deref(&self) -> &Flow {
        &self.0
    }
}
impl DerefMut for MutableFlow {
    fn deref_mut(&mut self) -> &mut Flow {
        &mut self.0
    }
}

impl Flow {
    /// `knownVariables`.
    pub fn known_variables(&self) -> Vec<DataFlowVariable> {
        let mut out: Vec<DataFlowVariable> = self.approved_type_statements.keys().cloned().collect();
        for k in self.direct_alias_map.keys() {
            let v = DataFlowVariable::Real(k.clone());
            if !self.approved_type_statements.contains_key(&v) {
                out.push(v);
            }
        }
        out
    }

    /// `unwrapVariable(DataFlowVariable)`.
    pub fn unwrap_variable(&self, variable: &DataFlowVariable) -> DataFlowVariable {
        match variable {
            DataFlowVariable::Real(r) => DataFlowVariable::Real(self.unwrap_real_variable(r)),
            v => v.clone(),
        }
    }

    /// `unwrapVariable(RealVariable)`.
    pub fn unwrap_real_variable(&self, variable: &RealVariable) -> RealVariable {
        self.direct_alias_map.get(variable).cloned().unwrap_or_else(|| variable.clone())
    }

    /// `getTypeStatementWithOneWayData`: all smart cast information for `variable`, including
    /// smart casts from one-way aliases to it.
    pub fn get_type_statement_with_one_way_data(&self, variable: &DataFlowVariable) -> Option<TypeStatement> {
        let unwrapped = self.unwrap_variable(variable);
        let own = self.approved_type_statements.get(&unwrapped);
        let mut one_way = Vec::new();
        if let DataFlowVariable::Real(r) = &unwrapped {
            self.transitive_closure(r, &mut one_way);
        }
        if one_way.is_empty() {
            return own.map(|s| s.with_variable(variable.clone()));
        }
        let mut combined = TypeStatement::new(variable.clone());
        if let Some(own) = own {
            combined.add_all(own);
        }
        for s in &one_way {
            combined.add_all(s);
        }
        Some(combined)
    }

    fn transitive_closure(&self, over: &RealVariable, to: &mut Vec<TypeStatement>) {
        if let Some(aliases) = self.one_way_alias_map.get(over) {
            for a in aliases.iter() {
                if let Some(s) = self.approved_type_statements.get(&DataFlowVariable::Real(a.clone())) {
                    to.push(s.clone());
                }
                self.transitive_closure(a, to);
            }
        }
    }

    /// `getTypeStatement`.
    pub fn get_type_statement(&self, variable: &DataFlowVariable) -> Option<TypeStatement> {
        self.approved_type_statements.get(&self.unwrap_variable(variable)).map(|s| s.with_variable(variable.clone()))
    }

    /// `getImplications`.
    pub fn get_implications(&self, variable: &DataFlowVariable) -> Option<&PVec<Implication>> {
        self.implications.get(variable)
    }

    /// `getVariable(fir, unwrapAlias, unwrapAliasInReceivers)`: unknown real variables are
    /// created but not remembered.
    pub fn get_variable<H: DfaHost + ?Sized>(
        &self,
        host: &H,
        fir: ExprRef,
        unwrap_alias: &mut dyn FnMut(&Flow, RealVariable, bool) -> Option<RealVariable>,
    ) -> Option<DataFlowVariable> {
        DataFlowVariable::of(host, fir, &mut |v, in_receivers| {
            let v = self.get_real_variable_if_known(&v).unwrap_or(v);
            unwrap_alias(self, v, in_receivers)
        })
    }

    /// `getVariableIfKnown(fir, ...)`: only real variables known by this flow are returned.
    pub fn get_variable_if_known<H: DfaHost + ?Sized>(
        &self,
        host: &H,
        fir: ExprRef,
        unwrap_alias: &mut dyn FnMut(&Flow, RealVariable, bool) -> Option<RealVariable>,
    ) -> Option<DataFlowVariable> {
        DataFlowVariable::of(host, fir, &mut |v, in_receivers| {
            let v = self.get_real_variable_if_known(&v)?;
            unwrap_alias(self, v, in_receivers)
        })
    }

    /// `getVariableIfKnown(RealVariable)`.
    pub fn get_real_variable_if_known(&self, variable: &RealVariable) -> Option<RealVariable> {
        self.real_variables.get(variable).cloned()
    }

    /// `allVariablesForDebug`.
    pub fn all_variables_for_debug(&self) -> Vec<DataFlowVariable> {
        let mut out = self.known_variables();
        let mut push = |v: &DataFlowVariable| {
            if !out.contains(v) {
                out.push(v.clone());
            }
        };
        for (k, imps) in self.implications.iter() {
            push(k);
            for i in imps.iter() {
                push(i.effect.variable());
            }
        }
        out
    }
}

impl PersistentFlow {
    #[inline]
    pub fn level(&self) -> u32 {
        self.0.level
    }

    /// `lowestCommonAncestor`.
    pub fn lowest_common_ancestor(&self, other: &PersistentFlow) -> Option<PersistentFlow> {
        let mut left = self.clone();
        let mut right = other.clone();
        while left.level > right.level {
            left = left.previous_flow.clone()?;
        }
        while right.level > left.level {
            right = right.previous_flow.clone()?;
        }
        while left != right {
            left = left.previous_flow.clone()?;
            right = right.previous_flow.clone()?;
        }
        Some(left)
    }

    /// `fork()`.
    pub fn fork(&self) -> MutableFlow {
        let mut f = (*self.0).clone();
        f.previous_flow = Some(self.clone());
        MutableFlow(f)
    }
}

impl MutableFlow {
    pub fn new() -> MutableFlow {
        MutableFlow::default()
    }

    /// `freeze()`.
    pub fn freeze(self) -> PersistentFlow {
        let mut f = self.0;
        f.level = f.previous_flow.as_ref().map_or(0, |p| p.level + 1);
        PersistentFlow(Arc::new(f))
    }

    /// `remember(fir, unwrapAlias, unwrapAliasInReceivers)`: unknown real variables are added
    /// to the set of known variables.
    pub fn remember<H: DfaHost + ?Sized>(
        &mut self,
        host: &H,
        fir: ExprRef,
        unwrap_alias: &mut dyn FnMut(&Flow, RealVariable, bool) -> Option<RealVariable>,
    ) -> Option<DataFlowVariable> {
        DataFlowVariable::of(host, fir, &mut |v, in_receivers| {
            let v = self.remember_with_receivers(v);
            unwrap_alias(&self.0, v, in_receivers)
        })
    }

    /// `remember(RealVariable)`.
    pub fn remember_variable(&mut self, variable: &RealVariable) -> RealVariable {
        let mapped = variable.map_receivers(|r| self.remember_variable(r));
        self.remember_with_receivers(mapped)
    }

    fn remember_with_receivers(&mut self, variable: RealVariable) -> RealVariable {
        if let Some(v) = self.real_variables.get(&variable) {
            return v.clone();
        }
        if let Some(d) = variable.dispatch_receiver() {
            add_to_set(&mut self.member_variables, d.clone(), variable.clone());
        }
        if let Some(e) = variable.extension_receiver() {
            add_to_set(&mut self.member_variables, e.clone(), variable.clone());
        }
        self.real_variables.insert(variable.clone(), variable.clone());
        variable
    }

    /// `replaceReceiverReferencesInMembers(from, to, processMember)`: the second argument of
    /// `process_member` is `member` with `from` replaced by `to` in its receivers.
    pub fn replace_receiver_references_in_members(
        &mut self,
        from: &RealVariable,
        to: Option<&RealVariable>,
        process_member: &mut dyn FnMut(&mut MutableFlow, &RealVariable, Option<RealVariable>),
    ) {
        let members: Vec<RealVariable> = self.member_variables.get(from).map(|s| s.keys().cloned().collect()).unwrap_or_default();
        for member in members {
            let remapped = to.map(|to| {
                let m = member.map_receivers(|r| if r == from { to.clone() } else { r.clone() });
                self.remember_with_receivers(m)
            });
            process_member(self, &member, remapped);
        }
    }
}

pub(crate) fn add_to_set(map: &mut PMap<RealVariable, PSet<RealVariable>>, key: RealVariable, value: RealVariable) {
    let mut existing = map.get(&key).cloned().unwrap_or_default();
    if existing.add(value) {
        map.insert(key, existing);
    }
}
