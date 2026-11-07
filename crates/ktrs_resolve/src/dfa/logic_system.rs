//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/LogicSystem.kt
//! (with the `isAcceptableForSmartcast` override of `FirDataFlowAnalyzer.createFirDataFlowAnalyzer`)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use std::collections::VecDeque;

use ktrs_sema::typesystem::common_supertype::common_super_type_or_null;
use ktrs_sema::typesystem::intersector::intersect_types;
use ktrs_sema::typesystem::type_utils::{self as tu, standard_types};
use ktrs_sema::typesystem::AbstractTypeChecker;
use ktrs_sema::types::{TypeId, TypeKind};
use rustc_hash::FxHashSet;

use super::flow::{Flow, MutableFlow, PersistentFlow};
use super::host::DfaHost;
use super::pmap::{PMap, PVec};
use super::statements::*;
use super::variables::{DataFlowVariable, RealVariable};

/// `LogicSystem`: stateless; the type context and the visibility check come from the host.
pub struct LogicSystem;

impl LogicSystem {
    /// `isAcceptableForSmartcast` (the `FirDataFlowAnalyzer` override).
    fn is_acceptable_for_smartcast<H: DfaHost + ?Sized>(host: &H, t: TypeId) -> bool {
        if tu::is_nullable_nothing(t) {
            return false;
        }
        let ctx = host.type_context();
        match t.kind() {
            TypeKind::Class { .. } => {
                let expanded = ctx.fully_expanded_type(t);
                let Some(class) = expanded.class_id() else { return false };
                if ctx.env.class_info(class).is_none() {
                    return false;
                }
                host.is_class_visible_for_smartcast(class).unwrap_or(true)
            }
            TypeKind::TypeParameter { param, .. } => {
                ctx.env.type_parameter_bounds(*param).iter().all(|b| Self::is_acceptable_for_smartcast(host, *b))
            }
            TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => {
                Self::is_acceptable_for_smartcast(host, *lower) && Self::is_acceptable_for_smartcast(host, *upper)
            }
            TypeKind::Intersection { types, .. } => types.iter().all(|x| Self::is_acceptable_for_smartcast(host, *x)),
            TypeKind::DefinitelyNotNull { original } => Self::is_acceptable_for_smartcast(host, *original),
            TypeKind::Captured { constructor, .. } => {
                constructor.data().supertypes.get().is_some_and(|s| s.iter().all(|x| Self::is_acceptable_for_smartcast(host, *x)))
            }
            TypeKind::IntegerLiteral { .. } => true,
            // Error types are class-like types whose symbol cannot be found.
            TypeKind::Error { .. } => false,
            TypeKind::Stub { .. } | TypeKind::TypeVariable { .. } => false,
        }
    }

    /// `joinFlow(flows, statementFlows, union)`.
    pub fn join_flow<H: DfaHost + ?Sized>(
        host: &H,
        flows: &[PersistentFlow],
        statement_flows: &[PersistentFlow],
        union: bool,
    ) -> MutableFlow {
        match flows.len() {
            0 => return MutableFlow::new(),
            1 => return flows[0].fork(),
            _ => {}
        }
        // If you're debugging this panic, most likely cause is that a node is not marked as dead
        // when all its input edges are dead.
        let mut common = flows[0].clone();
        for f in &flows[1..] {
            common = common.lowest_common_ancestor(f).unwrap_or_else(|| panic!("no common ancestor of flows"));
        }
        let mut result = common.fork();
        Self::merge_variables(&mut result, flows);
        Self::merge_assignments(&mut result, flows);
        if union {
            Self::copy_non_conflicting_aliases(&mut result, flows, &common);
        } else {
            Self::copy_common_aliases(&mut result, flows);
        }
        Self::copy_statements(host, &mut result, statement_flows, &common, union);
        Self::copy_implications(&mut result, statement_flows);
        result
    }

    /// `addLocalVariableAlias`.
    pub fn add_local_variable_alias(flow: &mut MutableFlow, alias: &RealVariable, underlying: &RealVariable) {
        if underlying == alias {
            return; // x = x
        }
        flow.direct_alias_map.insert(alias.clone(), underlying.clone());
        let set = flow.backwards_alias_map.get(underlying).map(|s| s.set_adding(alias.clone())).unwrap_or_else(|| PVec::from_vec(vec![alias.clone()]));
        flow.backwards_alias_map.insert(underlying.clone(), set);
    }

    /// `addOneWayAlias`.
    pub fn add_one_way_alias(flow: &mut MutableFlow, alias: &RealVariable, underlying: &RealVariable) {
        if underlying == alias {
            return;
        }
        let set = flow.one_way_alias_map.get(underlying).map(|s| s.set_adding(alias.clone())).unwrap_or_else(|| PVec::from_vec(vec![alias.clone()]));
        flow.one_way_alias_map.insert(underlying.clone(), set);
    }

    /// `copyImplicationsForOneWayAlias`.
    pub fn copy_implications_for_one_way_alias(flow: &mut MutableFlow, alias: &RealVariable, underlying: &RealVariable) {
        if underlying == alias {
            return;
        }
        let Some(implications) = flow.implications.get(&DataFlowVariable::Real(underlying.clone())).cloned() else { return };
        for i in implications.iter() {
            let condition = OperationStatement { variable: DataFlowVariable::Real(alias.clone()), operation: i.condition.operation };
            Self::add_implication(flow, Implication { condition, effect: i.effect.clone() });
        }
    }

    /// `addTypeStatement`: returns the new statement if anything changed.
    pub fn add_type_statement(flow: &mut MutableFlow, statement: &TypeStatement) -> Option<TypeStatement> {
        if statement.is_empty() {
            return None;
        }
        let variable = &statement.variable;
        let new = match flow.approved_type_statements.get(variable) {
            Some(old) => {
                let upper = old.upper_types.set_adding_all(statement.upper_types.iter());
                let lower = old.lower_types.set_adding_all(statement.lower_types.iter());
                if upper.ptr_eq(&old.upper_types) && lower.ptr_eq(&old.lower_types) {
                    return None;
                }
                TypeStatement { variable: variable.clone(), upper_types: upper, lower_types: lower }
            }
            None => statement.clone(),
        };
        flow.approved_type_statements.insert(variable.clone(), new.clone());
        Some(new)
    }

    /// `addTypeStatements`.
    pub fn add_type_statements(flow: &mut MutableFlow, statements: &TypeStatements) -> Vec<TypeStatement> {
        statements.values().filter_map(|s| Self::add_type_statement(flow, s)).collect()
    }

    /// `addImplication`.
    pub fn add_implication(flow: &mut MutableFlow, implication: Implication) {
        let effect = &implication.effect;
        let redundant = match effect {
            Statement::Operation(o) => *o == implication.condition || (o.variable.is_synthetic() && !flow.implications.contains_key(&o.variable)),
            Statement::Type(t) => t.is_empty() || Self::contains_already(flow, t),
        };
        if redundant {
            return;
        }
        let variable = implication.condition.variable.clone();
        let list = match flow.implications.get(&variable) {
            Some(l) => l.pushed(implication),
            None => PVec::from_vec(vec![implication]),
        };
        flow.implications.insert(variable, list);
    }

    fn contains_already(flow: &Flow, effect: &TypeStatement) -> bool {
        let Some(approved) = flow.approved_type_statements.get(&effect.variable) else { return false };
        approved.upper_types.set_contains_all(&effect.upper_types) && approved.lower_types.set_contains_all(&effect.lower_types)
    }

    /// `translateVariableFromConditionInStatements`.
    pub fn translate_variable_from_condition_in_statements(
        flow: &mut MutableFlow,
        original: &DataFlowVariable,
        new: &DataFlowVariable,
        transform: &mut dyn FnMut(Implication) -> Option<Implication>,
    ) {
        let statements = if original.is_synthetic() { flow.implications.remove(original) } else { flow.implications.get(original).cloned() };
        let Some(statements) = statements.filter(|s| !s.is_empty()) else { return };
        let mut list: Vec<Implication> = flow.implications.get(new).map(|l| l.to_vec()).unwrap_or_default();
        for it in statements.iter() {
            let translated = Implication {
                condition: OperationStatement { variable: new.clone(), operation: it.condition.operation },
                effect: it.effect.clone(),
            };
            if let Some(t) = transform(translated) {
                list.push(t);
            }
        }
        flow.implications.insert(new.clone(), PVec::from_vec(list));
    }

    /// `approveOperationStatement(flow: PersistentFlow, statement)`.
    pub fn approve_operation_statement_persistent(flow: &Flow, statement: &OperationStatement) -> TypeStatements {
        let mut implications = flow.implications.clone();
        Self::approve_operation_statement_impl(&mut implications, statement, false, false)
    }

    /// `approveOperationStatement(flow: MutableFlow, statement, removeApprovedOrImpossible)`.
    pub fn approve_operation_statement(flow: &mut MutableFlow, statement: &OperationStatement, remove_approved_or_impossible: bool) -> TypeStatements {
        Self::approve_operation_statement_impl(&mut flow.implications, statement, remove_approved_or_impossible, true)
    }

    /// `recordNewAssignment`.
    pub fn record_new_assignment(flow: &mut MutableFlow, variable: &RealVariable, index: i32) {
        Self::replace_variable(flow, variable, None);
        flow.assignment_index.insert(variable.clone(), index);
    }

    /// `isSameValueIn`.
    pub fn is_same_value_in(a: &Flow, b: &Flow, variable: &RealVariable) -> bool {
        a.assignment_index.get(variable) == b.assignment_index.get(variable)
    }

    fn merge_variables(result: &mut MutableFlow, flows: &[PersistentFlow]) {
        for flow in flows {
            result.real_variables.merge_from(&flow.real_variables, &mut |a, _| a.clone());
            result.member_variables.merge_from(&flow.member_variables, &mut |a, b| {
                let mut s = a.clone();
                s.merge_from(b, &mut |_, _| ());
                s
            });
        }
    }

    fn merge_assignments(result: &mut MutableFlow, flows: &[PersistentFlow]) {
        // If a variable was reassigned in one branch, it was reassigned at the join point.
        let mut reassigned: indexmap::IndexMap<RealVariable, i32, rustc_hash::FxBuildHasher> = Default::default();
        for flow in flows {
            if flow.assignment_index.ptr_eq(&result.assignment_index) {
                continue;
            }
            // Only entries that differ from the common ancestor (shared subtrees are skipped).
            flow.assignment_index.for_each_diff(&result.assignment_index, &mut |variable| {
                if let Some(index) = flow.assignment_index.get(variable) {
                    let e = reassigned.entry(variable.clone()).or_insert(0);
                    *e = (*e).max(*index);
                }
            });
        }
        for (variable, index) in reassigned {
            Self::record_new_assignment(result, &variable, index);
        }
    }

    fn copy_common_aliases(result: &mut MutableFlow, flows: &[PersistentFlow]) {
        let first = &flows[0];
        let direct: Vec<(RealVariable, RealVariable)> = first.direct_alias_map.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
        for (from, to) in direct {
            if result.direct_alias_map.get(&from) != Some(&to) && flows.iter().all(|f| f.unwrap_real_variable(&from) == to) {
                Self::add_local_variable_alias(result, &from, &to);
            }
        }
        let one_way: Vec<(RealVariable, PVec<RealVariable>)> = first.one_way_alias_map.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
        for (to, froms) in one_way {
            for from in froms.iter() {
                if flows.iter().all(|f| f.one_way_alias_map.get(&to).is_some_and(|s| s.contains(from))) {
                    Self::add_one_way_alias(result, from, &to);
                }
            }
        }
    }

    fn copy_non_conflicting_aliases(result: &mut MutableFlow, flows: &[PersistentFlow], common: &PersistentFlow) {
        let mut candidates: indexmap::IndexMap<RealVariable, Option<RealVariable>, rustc_hash::FxBuildHasher> = Default::default();
        for flow in flows {
            for (from, to) in flow.direct_alias_map.iter() {
                if common.assignment_index.get(from) == flow.assignment_index.get(from) {
                    continue; // f({ a = b }, { notReassigning() }) -> a = b
                }
                let value = match candidates.get(from) {
                    // f({ a = b }, { a = c }) -> a = b or c; can't express that, so just don't
                    Some(existing) if existing.as_ref() != Some(to) => None,
                    _ => Some(to.clone()),
                };
                candidates.insert(from.clone(), value);
            }
        }
        for (from, to) in candidates {
            if let Some(to) = to {
                Self::add_local_variable_alias(result, &from, &to);
            }
        }
    }

    fn copy_statements<H: DfaHost + ?Sized>(host: &H, result: &mut MutableFlow, flows: &[PersistentFlow], common: &PersistentFlow, union: bool) {
        // Upstream visits `flows.flatMap { it.knownVariables }`. A variable whose statement and alias are
        // the same in every flow and in `result` (forked from `common`) keeps its statement, so only
        // variables that differ somewhere need to be visited: this keeps joins O(changes).
        let mut variables: Vec<DataFlowVariable> = Vec::new();
        let mut seen: FxHashSet<DataFlowVariable> = FxHashSet::default();
        let mut changed: Vec<DataFlowVariable> = Vec::new();
        for f in flows {
            f.approved_type_statements.for_each_diff(&common.approved_type_statements, &mut |v| changed.push(v.clone()));
            f.direct_alias_map.for_each_diff(&common.direct_alias_map, &mut |v| changed.push(DataFlowVariable::Real(v.clone())));
        }
        result.approved_type_statements.for_each_diff(&common.approved_type_statements, &mut |v| changed.push(v.clone()));
        result.direct_alias_map.for_each_diff(&common.direct_alias_map, &mut |v| changed.push(DataFlowVariable::Real(v.clone())));
        for v in changed {
            if seen.contains(&v) {
                continue;
            }
            let known = flows.iter().any(|f| f.approved_type_statements.contains_key(&v) || v.as_real().is_some_and(|r| f.direct_alias_map.contains_key(r)));
            if known {
                seen.insert(v.clone());
                variables.push(v);
            }
        }
        'vars: for variable in variables {
            let statement = if variable.as_real().is_some_and(|r| result.direct_alias_map.contains_key(r)) {
                continue; // statements about alias == statements about aliased variable
            } else if !union {
                // if (condition) { /* x: S1 */ } else { /* x: S2 */ } // -> x: S1 | S2
                let mut statements = Vec::new();
                for f in flows {
                    match f.get_type_statement(&variable) {
                        Some(s) => push_unique(&mut statements, s),
                        None => continue 'vars,
                    }
                }
                Self::or(host, &statements)
            } else if Self::assignment_index_of(result, &variable) == Self::assignment_index_of(common, &variable) {
                // callAllInSomeOrder({ /* x: S1 */ }, { /* x: S2 */ }) // -> x: S1 & S2
                let mut statements = Vec::new();
                for f in flows {
                    if let Some(s) = f.get_type_statement(&variable) {
                        push_unique(&mut statements, s);
                    }
                }
                Self::and_all(&statements)
            } else {
                // callAllInSomeOrder({ x = ...; /* x: S1 */ }, { x = ...; /* x: S2 */ }, { /* x: S3 */ }) // -> x: S1 | S2
                let mut by_assignment: indexmap::IndexMap<i32, Vec<Option<TypeStatement>>, rustc_hash::FxBuildHasher> = Default::default();
                for f in flows {
                    let key = Self::assignment_index_of(f, &variable).unwrap_or(-1);
                    by_assignment.entry(key).or_default().push(f.get_type_statement(&variable));
                }
                by_assignment.shift_remove(&Self::assignment_index_of(common, &variable).unwrap_or(-1));
                let mut ors = Vec::new();
                for group in by_assignment.values() {
                    let mut statements = Vec::new();
                    for s in group.iter().flatten() {
                        push_unique(&mut statements, s.clone());
                    }
                    match Self::and_all(&statements) {
                        Some(s) => push_unique(&mut ors, s),
                        None => continue 'vars,
                    }
                }
                Self::or(host, &ors)
            };
            if let Some(statement) = statement.filter(|s| s.is_not_empty()) {
                result.approved_type_statements.insert(variable, statement);
            }
        }
    }

    fn assignment_index_of(flow: &Flow, variable: &DataFlowVariable) -> Option<i32> {
        variable.as_real().and_then(|r| flow.assignment_index.get(r).copied())
    }

    fn copy_implications(result: &mut MutableFlow, flows: &[PersistentFlow]) {
        if flows.len() == 1 {
            // implications += flows.first().implications
            let from = &flows[0].implications;
            result.implications.merge_from(from, &mut |_, b| b.clone());
        }
        // else: TODO upstream (KT-65293): compute common implications?
    }

    /// `MutableFlow.replaceVariable(variable, replacement)`.
    fn replace_variable(flow: &mut MutableFlow, variable: &RealVariable, replacement: Option<&RealVariable>) {
        if let Some(original) = flow.direct_alias_map.remove(variable) {
            // All statements should've been made about whatever variable this is an alias to.
            let siblings = flow.backwards_alias_map.get(&original).cloned().expect("alias without backwards entry");
            if siblings.len() > 1 {
                let rest: Vec<RealVariable> = siblings.iter().filter(|s| *s != variable).cloned().collect();
                flow.backwards_alias_map.insert(original.clone(), PVec::from_vec(rest));
            } else {
                flow.backwards_alias_map.remove(&original);
            }
            if let Some(replacement) = replacement {
                Self::add_local_variable_alias(flow, replacement, &original);
            }
        } else {
            let backwards_aliases = flow.backwards_alias_map.remove(variable);
            // If asked to remove the variable but there are aliases, replace with a new representative.
            let replacement_or_next: Option<RealVariable> =
                replacement.cloned().or_else(|| backwards_aliases.as_ref().and_then(|b| b.first().cloned()));
            flow.replace_receiver_references_in_members(variable, replacement_or_next.as_ref(), &mut |flow, old, new| {
                Self::replace_variable(flow, old, new.as_ref())
            });
            replace_variable_in_implications(&mut flow.implications, variable, replacement_or_next.as_ref());
            if let Some(existing) = flow.approved_type_statements.remove(&DataFlowVariable::Real(variable.clone())) {
                if let Some(to) = &replacement_or_next {
                    let to = DataFlowVariable::Real(to.clone());
                    flow.approved_type_statements.insert(to.clone(), existing.with_variable(to));
                }
            }

            if let (Some(backwards), Some(next)) = (&backwards_aliases, &replacement_or_next) {
                flow.direct_alias_map.remove(next);
                let without_self: Vec<RealVariable> = backwards.iter().filter(|b| *b != next).cloned().collect();
                if !without_self.is_empty() {
                    for b in &without_self {
                        flow.direct_alias_map.insert(b.clone(), next.clone());
                    }
                    let set = match flow.backwards_alias_map.get(next) {
                        Some(s) => s.set_adding_all(without_self.iter()),
                        None => PVec::from_vec(without_self),
                    };
                    flow.backwards_alias_map.insert(next.clone(), set);
                }
            }

            let one_way = flow.one_way_alias_map.remove(variable);
            if let (Some(one_way), Some(next)) = (&one_way, &replacement_or_next) {
                let without_self: Vec<RealVariable> = one_way.iter().filter(|b| *b != next).cloned().collect();
                if !without_self.is_empty() {
                    let set = match flow.one_way_alias_map.get(next) {
                        Some(s) => s.set_adding_all(without_self.iter()),
                        None => PVec::from_vec(without_self),
                    };
                    flow.one_way_alias_map.insert(next.clone(), set);
                }
            }
            let entries: Vec<(RealVariable, PVec<RealVariable>)> = flow
                .one_way_alias_map
                .iter()
                .filter(|(_, aliases)| aliases.contains(variable))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (another, aliases) in entries {
                let without_self: Vec<RealVariable> = aliases.iter().filter(|a| *a != variable).cloned().collect();
                match &replacement_or_next {
                    Some(next) => {
                        let s = PVec::from_vec(without_self).set_adding(next.clone());
                        flow.one_way_alias_map.insert(another, s);
                    }
                    None if !without_self.is_empty() => {
                        flow.one_way_alias_map.insert(another, PVec::from_vec(without_self));
                    }
                    None => {
                        flow.one_way_alias_map.remove(&another);
                    }
                }
            }
        }
    }

    fn approve_operation_statement_impl(
        logic_statements: &mut PMap<DataFlowVariable, PVec<Implication>>,
        approved_statement: &OperationStatement,
        remove_approved_or_impossible: bool,
        mutate: bool,
    ) -> TypeStatements {
        let mut result: TypeStatements = Default::default();
        let mut queue: VecDeque<OperationStatement> = VecDeque::new();
        queue.push_back(approved_statement.clone());
        let mut approved: FxHashSet<OperationStatement> = FxHashSet::default();
        let st = standard_types();
        while let Some(next) = queue.pop_front() {
            // Defense from cycles in facts
            if !remove_approved_or_impossible && !approved.insert(next.clone()) {
                continue;
            }
            let operation = next.operation;
            let variable = next.variable.clone();
            let implied_type = match operation {
                Operation::EqNull => st.nullable_nothing,
                // `StandardTypes.NullableNonError`: rich errors are not modeled, `Any?` is its erasure.
                Operation::IsNullableNonError => st.nullable_any,
                _ => st.any,
            };
            let rs = result.entry(variable.clone()).or_insert_with(|| TypeStatement::new(variable.clone()));
            rs.upper_types = rs.upper_types.set_adding(implied_type);
            match operation {
                Operation::EqTrue => rs.lower_types = rs.lower_types.set_adding(DfaType::BooleanLiteral(false)),
                Operation::EqFalse => rs.lower_types = rs.lower_types.set_adding(DfaType::BooleanLiteral(true)),
                _ => {}
            }

            let Some(statements) = logic_statements.get(&variable).cloned() else { continue };
            let mut still_unknown: Vec<Implication> = Vec::new();
            let mut changed = false;
            for it in statements.iter() {
                let known = it.condition.operation.value_if_known(operation);
                if known == Some(true) {
                    match &it.effect {
                        Statement::Operation(o) => queue.push_back(o.clone()),
                        Statement::Type(t) => {
                            let e = result.entry(t.variable.clone()).or_insert_with(|| TypeStatement::new(t.variable.clone()));
                            e.add_all(t);
                        }
                    }
                }
                if remove_approved_or_impossible && known.is_some() {
                    changed = true;
                } else {
                    still_unknown.push(it.clone());
                }
            }
            if changed && mutate {
                if still_unknown.is_empty() {
                    logic_statements.remove(&variable);
                } else {
                    logic_statements.insert(variable, PVec::from_vec(still_unknown));
                }
            }
        }
        result
    }

    /// `approveTypeStatement`.
    pub fn approve_type_statement<H: DfaHost + ?Sized>(host: &H, flow: &Flow, statement: &TypeStatement) -> bool {
        let variable = &statement.variable;
        let type_from_var = match variable {
            DataFlowVariable::Synthetic(e) => host.resolved_type(*e),
            DataFlowVariable::Real(r) => Some(r.original_type()),
        };
        let known = flow.get_type_statement(variable);
        let approved = match (known, type_from_var) {
            (Some(mut k), Some(t)) => {
                k.upper_types = k.upper_types.set_adding(t);
                k
            }
            (Some(k), None) => k,
            (None, Some(t)) => TypeStatement { variable: variable.clone(), upper_types: PVec::from_vec(vec![t]), lower_types: PVec::default() },
            (None, None) => return false,
        };
        let approved_upper = Self::get_unified_upper_type(host, std::slice::from_ref(&approved));
        let approved_lower = Self::get_intersected_lower_type(host, std::slice::from_ref(&approved));
        let statement_upper = Self::get_unified_upper_type(host, std::slice::from_ref(statement));
        let statement_lower = Self::get_intersected_lower_type(host, std::slice::from_ref(statement));
        let ctx = host.type_context();
        let sub = |a: TypeId, b: TypeId| AbstractTypeChecker::is_subtype_of_ctx(ctx, a, b, false);
        (approved_upper.is_none() || statement_upper.is_none() || sub(approved_upper.unwrap(), statement_upper.unwrap()))
            && (approved_lower.is_none() || statement_upper.is_none() || !sub(statement_upper.unwrap(), approved_lower.unwrap()))
            && (statement_lower.is_none() || approved_upper.is_none() || !sub(approved_upper.unwrap(), statement_lower.unwrap()))
    }

    // ------------------------------- Public TypeStatement util functions -------------------------------

    /// `orForTypeStatements`.
    pub fn or_for_type_statements<H: DfaHost + ?Sized>(host: &H, left: &TypeStatements, right: &TypeStatements) -> TypeStatements {
        if left.is_empty() {
            return left.clone();
        }
        if right.is_empty() {
            return right.clone();
        }
        let mut out = TypeStatements::default();
        for (variable, l) in left {
            let Some(r) = right.get(variable) else { continue };
            let mut v = vec![l.clone()];
            push_unique(&mut v, r.clone());
            if let Some(s) = Self::or(host, &v) {
                out.insert(variable.clone(), s);
            }
        }
        out
    }

    /// `andForTypeStatements`.
    pub fn and_for_type_statements(left: &TypeStatements, right: &TypeStatements) -> TypeStatements {
        if left.is_empty() {
            return right.clone();
        }
        if right.is_empty() {
            return left.clone();
        }
        let mut out = left.clone();
        for (variable, r) in right {
            let s = Self::and(out.get(variable), r);
            out.insert(variable.clone(), s);
        }
        out
    }

    /// `and(a, b)`.
    pub fn and(a: Option<&TypeStatement>, b: &TypeStatement) -> TypeStatement {
        match a {
            Some(a) => {
                let mut r = a.clone();
                r.add_all(b);
                r
            }
            None => b.clone(),
        }
    }

    /// `and(statements)` (`statements` is a set: callers dedupe).
    pub fn and_all(statements: &[TypeStatement]) -> Option<TypeStatement> {
        let (first, rest) = statements.split_first()?;
        let mut r = first.clone();
        for s in rest {
            r.add_all(s);
        }
        Some(r)
    }

    /// `or(statements)` (`statements` is a set: callers dedupe).
    pub fn or<H: DfaHost + ?Sized>(host: &H, statements: &[TypeStatement]) -> Option<TypeStatement> {
        match statements.len() {
            0 => return None,
            1 => return Some(statements[0].clone()),
            _ => {}
        }
        let variable = statements[0].variable.clone();
        debug_assert!(statements.iter().all(|s| s.variable == variable), "folding statements for different variables");
        if statements.iter().any(|s| s.is_empty()) {
            return None;
        }
        let ctx = host.type_context();
        let unified = Self::get_unified_upper_type(host, statements);
        let new_upper = match unified {
            None => vec![],
            Some(t) if tu::is_nullable_any(t) => vec![],
            Some(t) if Self::is_acceptable_for_smartcast(host, t) => vec![t],
            Some(t) if ctx.can_be_null(t, false) => vec![],
            Some(_) => vec![ctx.any_type()],
        };
        let mut new_lower: Vec<DfaType> = Vec::new();
        if let Some(t) = Self::get_intersected_lower_type(host, statements) {
            new_lower.push(DfaType::Cone(t));
        }
        for s in Self::get_common_excluded_values(statements) {
            if !new_lower.contains(&s) {
                new_lower.push(s);
            }
        }
        if !new_upper.is_empty() || !new_lower.is_empty() {
            Some(TypeStatement { variable, upper_types: PVec::from_vec(new_upper), lower_types: PVec::from_vec(new_lower) })
        } else {
            None
        }
    }

    fn get_unified_upper_type<H: DfaHost + ?Sized>(host: &H, statements: &[TypeStatement]) -> Option<TypeId> {
        let ctx = host.type_context();
        let intersected: Vec<TypeId> = statements
            .iter()
            .map(|s| if s.upper_types.is_empty() { ctx.nullable_any_type() } else { intersect_types(ctx, &s.upper_types, None) })
            .collect();
        common_super_type_or_null(ctx, &intersected)
    }

    fn get_intersected_lower_type<H: DfaHost + ?Sized>(host: &H, statements: &[TypeStatement]) -> Option<TypeId> {
        let ctx = host.type_context();
        let mut all = Vec::new();
        for s in statements {
            let cones: Vec<TypeId> = s.lower_types.iter().filter_map(|t| if let DfaType::Cone(c) = t { Some(*c) } else { None }).collect();
            if cones.is_empty() {
                all.push(ctx.nothing_type());
            } else {
                all.extend(cones);
            }
        }
        let t = intersect_types(ctx, &all, None);
        (!tu::is_nothing(t)).then_some(t)
    }

    fn get_common_excluded_values(statements: &[TypeStatement]) -> Vec<DfaType> {
        let mut counts: indexmap::IndexMap<DfaType, usize, rustc_hash::FxBuildHasher> = Default::default();
        for s in statements {
            for t in s.lower_types.iter() {
                if let DfaType::Symbol(_) = t {
                    *counts.entry(*t).or_insert(0) += 1;
                }
            }
        }
        counts.into_iter().filter(|(_, c)| *c == statements.len()).map(|(t, _)| t).collect()
    }
}

fn push_unique(v: &mut Vec<TypeStatement>, s: TypeStatement) {
    if !v.contains(&s) {
        v.push(s);
    }
}

/// `MutableMap<DataFlowVariable, PersistentList<Implication>>.replaceVariable(from, to)`.
fn replace_variable_in_implications(map: &mut PMap<DataFlowVariable, PVec<Implication>>, from: &RealVariable, to: Option<&RealVariable>) {
    let from_var = DataFlowVariable::Real(from.clone());
    let existing = map.remove(&from_var);
    let mut to_replace = Vec::new();
    for (variable, implications) in map.iter() {
        let new: Vec<Implication> = match to {
            Some(to) => implications.iter().map(|i| replace_in_implication(i, from, to)).collect(),
            None => implications.iter().filter(|i| i.effect.variable().as_real() != Some(from)).cloned().collect(),
        };
        if new.as_slice() != &**implications {
            to_replace.push((variable.clone(), new));
        }
    }
    for (variable, implications) in to_replace {
        if implications.is_empty() {
            map.remove(&variable);
        } else {
            map.insert(variable, PVec::from_vec(implications));
        }
    }
    if let (Some(existing), Some(to)) = (existing, to) {
        let new: Vec<Implication> = existing.iter().map(|i| replace_in_implication(i, from, to)).collect();
        map.insert(DataFlowVariable::Real(to.clone()), PVec::from_vec(new));
    }
}

fn replace_in_implication(i: &Implication, from: &RealVariable, to: &RealVariable) -> Implication {
    if i.condition.variable.as_real() == Some(from) {
        Implication {
            condition: OperationStatement { variable: DataFlowVariable::Real(to.clone()), operation: i.condition.operation },
            effect: i.effect.replace_variable(from, to),
        }
    } else if i.effect.variable().as_real() == Some(from) {
        Implication { condition: i.condition.clone(), effect: i.effect.replace_variable(from, to) }
    } else {
        i.clone()
    }
}
