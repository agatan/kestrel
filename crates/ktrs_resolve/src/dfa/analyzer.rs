//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/dfa/FirDataFlowAnalyzer.kt
//! (`DataFlowAnalyzerContext` and `FirDataFlowAnalyzer`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! `DataFlowAnalyzer` holds the state of `DataFlowAnalyzerContext` (graph builder, assignment
//! analyzer, assignment counter) and the current smart cast position. Body resolution calls its
//! methods at the same points `FirExpressionsResolveTransformer`/`FirDeclarationsResolveTransformer`
//! call `dataFlowAnalyzer.*`; the FIR facts those methods read from elements are passed as
//! arguments or read through `DfaHost`.
//!
//! Rich errors (`ConeUnionType`, `RichError`/`NonError` classes, error-safe calls) are not
//! modeled: their branches are omitted, `IsNullableNonError` statements are still produced for
//! `!.` safe calls.

use smallvec::SmallVec;

use ktrs_sema::hir::{DeclKind, EqualityOperator, TypeOperator};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::typesystem::substitution::{substitutor_by_map, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils::{self as tu, standard_types};
use ktrs_sema::types::{TypeId, TypeKind};

use super::assignments::LocalVariableAssignmentAnalyzer;
use super::cfg::builder::{hir_decl, AnonymousFunctionReturnExpressionInfo, CfgExitClassResult, ControlFlowGraphBuilder};
use super::cfg::*;
use super::contracts::{approve_contract_statement, is_in_place, EffectDeclaration};
use super::flow::{Flow, MutableFlow, PersistentFlow};
use super::host::*;
use super::logic_system::LogicSystem;
use super::statements::*;
use super::variables::{unwrap_smartcast_expression, DataFlowVariable, RealVariable, SmartcastStability};

/// `FirDataFlowAnalyzer.SmartCastStatement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartCastStatement {
    pub upper_types: Vec<TypeId>,
    pub upper_types_stability: SmartcastStability,
    pub lower_types: Vec<DfaType>,
    pub lower_types_stability: SmartcastStability,
}

type Builder<'b, H> = &'b mut dyn FnMut(&mut DataFlowAnalyzer, &mut H, FlowPath, &mut MutableFlow);

/// `DataFlowAnalyzerContext` + `FirDataFlowAnalyzer`.
#[derive(Default)]
pub struct DataFlowAnalyzer {
    pub graph_builder: ControlFlowGraphBuilder,
    pub variable_assignment_analyzer: LocalVariableAssignmentAnalyzer,
    assignment_counter: i32,
    /// `currentSmartCastPosition`: the flow type statements are taken from during resolution.
    current_smart_cast_position: Option<PersistentFlow>,
    /// The current position is the flow being built by `buildDefaultFlow` (`currentSmartCastPosition === mutableFlow`).
    position_is_building: bool,
    /// `FirWhenBranch.condition` of branches whose condition was exited.
    branch_conditions: rustc_hash::FxHashMap<BranchRef, ExprRef>,
}

fn is_boolean(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, nullable: false, .. } if *class == standard_class_ids().boolean)
}

fn is_boolean_or_nullable_boolean(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, .. } if *class == standard_class_ids().boolean)
}

/// `isSmartcastPrimitive`.
fn is_smartcast_primitive(t: TypeId) -> bool {
    t.class_id() == Some(standard_class_ids().string)
}

impl DataFlowAnalyzer {
    pub fn new() -> Self {
        Self::default()
    }

    /// `DataFlowAnalyzerContext.reset`.
    pub fn reset(&mut self) {
        self.graph_builder.reset();
        self.variable_assignment_analyzer.reset();
    }

    /// `newAssignmentIndex`.
    fn new_assignment_index(&mut self) -> i32 {
        let i = self.assignment_counter;
        self.assignment_counter += 1;
        i
    }

    pub fn cfg(&self) -> &Cfg {
        &self.graph_builder.cfg
    }

    // ----------------------------------- Requests -----------------------------------

    /// `RealVariable.computeEffectiveStability`.
    pub fn compute_effective_stability<H: DfaHost + ?Sized>(&self, host: &H, v: &RealVariable, flow: &Flow, target_types: Option<&[TypeId]>) -> SmartcastStability {
        let stability = v.get_stability(flow, host);
        if stability == SmartcastStability::CapturedVariable && !self.is_unstable_local_variable(host, v, target_types) {
            return SmartcastStability::StableValue;
        }
        stability
    }

    /// `RealVariable.isUnstableLocalVariable`.
    fn is_unstable_local_variable<H: DfaHost + ?Sized>(&self, host: &H, v: &RealVariable, types: Option<&[TypeId]>) -> bool {
        let local_var = match v.symbol() {
            DfaSymbol::Callable(c) => match host.variable_decl_info(v.symbol()) {
                VariableDeclInfo::Property(p) if p.is_effectively_local && p.is_var => host.local_property_decl(c),
                _ => None,
            },
            _ => None,
        };
        local_var.is_some_and(|d| self.variable_assignment_analyzer.is_unstable_in_current_scope(host.type_context(), d, types))
            || v.dispatch_receiver().is_some_and(|r| self.is_unstable_local_variable(host, r, None))
    }

    fn stability_of<H: DfaHost + ?Sized>(&self, host: &H, v: &DataFlowVariable, flow: &Flow, target_types: Option<&[TypeId]>) -> SmartcastStability {
        match v {
            DataFlowVariable::Real(r) => self.compute_effective_stability(host, r, flow, target_types),
            DataFlowVariable::Synthetic(_) => SmartcastStability::StableValue,
        }
    }

    pub fn current_smart_cast_position(&self) -> Option<&PersistentFlow> {
        self.current_smart_cast_position.as_ref()
    }

    /// `getTypeUsingSmartcastInfo(expression)`.
    pub fn get_type_using_smartcast_info<H: DfaHost + ?Sized>(&self, host: &H, expression: ExprRef) -> Option<SmartCastStatement> {
        self.get_type_using_smartcast_info_with_upper_type(host, expression, None)
    }

    /// `getTypeUsingSmartcastInfo(expression, augmentTypeStatement)` with an augmentation adding
    /// `extra_upper` to the upper types of the statement (the type of an explicit backing field
    /// for the receiver of an implicit invoke, which gets no CFG node).
    pub fn get_type_using_smartcast_info_with_upper_type<H: DfaHost + ?Sized>(&self, host: &H, expression: ExprRef, extra_upper: Option<TypeId>) -> Option<SmartCastStatement> {
        let flow = self.current_smart_cast_position.as_ref()?;
        let augment = |variable: &DataFlowVariable, statement: Option<TypeStatement>| -> Option<TypeStatement> {
            let Some(t) = extra_upper else { return statement };
            let mut s = statement.unwrap_or_else(|| TypeStatement::new(variable.clone()));
            let mut upper = s.upper_types.to_vec();
            upper.push(t);
            s.upper_types = super::pmap::PVec::from_vec(upper);
            Some(s)
        };
        let mut variable = DataFlowVariable::Synthetic(expression);
        let mut statement = augment(&variable, flow.get_type_statement_with_one_way_data(&variable)).filter(|s| s.is_not_empty());
        if statement.is_none() {
            // Can have an unstable alias to a stable variable, so don't resolve aliases here.
            variable = self.get_known_variable_without_unwrapping_alias(host, flow, expression)?;
            statement = augment(&variable, flow.get_type_statement_with_one_way_data(&variable)).filter(|s| s.is_not_empty());
        }
        self.build_smart_cast_statement(host, flow, &variable, statement.as_ref())
    }

    /// `buildSmartCastStatement`.
    pub fn build_smart_cast_statement<H: DfaHost + ?Sized>(
        &self,
        host: &H,
        flow: &Flow,
        variable: &DataFlowVariable,
        statement: Option<&TypeStatement>,
    ) -> Option<SmartCastStatement> {
        let upper = statement.map(|s| s.upper_types.to_vec());
        let upper_stability = match &upper {
            Some(u) => self.stability_of(host, variable, flow, Some(u)),
            None => SmartcastStability::StableValue,
        };
        // If there are any assignments to local variables, we can no longer guarantee that the lower type bound is correct.
        let stability_with_no_target_types = self.stability_of(host, variable, flow, None);
        let lower = statement.map(|s| s.lower_types.to_vec());
        let unwrapped = flow.unwrap_variable(variable);
        let lower_from_variable = if &unwrapped == variable { None } else { self.infer_lower_types_from_variable(host, &unwrapped) };
        let non_empty = |v: Option<usize>| v.is_some_and(|l| l > 0);
        if non_empty(upper.as_ref().map(|v| v.len())) || non_empty(lower.as_ref().map(|v| v.len())) || non_empty(lower_from_variable.as_ref().map(|v| v.len())) {
            let mut lower_types = lower.unwrap_or_default();
            for t in lower_from_variable.unwrap_or_default() {
                if !lower_types.contains(&t) {
                    lower_types.push(t);
                }
            }
            Some(SmartCastStatement {
                upper_types: upper.unwrap_or_default(),
                upper_types_stability: upper_stability,
                lower_types,
                lower_types_stability: stability_with_no_target_types,
            })
        } else {
            None
        }
    }

    fn infer_lower_types_from_variable<H: DfaHost + ?Sized>(&self, host: &H, v: &DataFlowVariable) -> Option<Vec<DfaType>> {
        let DataFlowVariable::Real(r) = v else { return None };
        let DfaSymbol::Callable(c) = r.symbol() else { return None };
        if host.variable_decl_info(r.symbol()) != VariableDeclInfo::EnumEntry {
            return None;
        }
        let siblings = host.enum_siblings(c);
        (!siblings.is_empty()).then(|| siblings.into_iter().map(DfaType::Symbol).collect())
    }

    /// `returnExpressionsOfAnonymousFunction`.
    pub fn return_expressions_of_anonymous_function<H: DfaHost + ?Sized>(&self, host: &H, function: DeclKey) -> Vec<AnonymousFunctionReturnExpressionInfo> {
        self.graph_builder.return_expressions_of_anonymous_function(host, function).unwrap_or_else(|| panic!("anonymous function {:?} not analyzed", function))
    }

    /// `getOrCreateVariable`.
    pub fn get_or_create_variable<H: DfaHost + ?Sized>(&self, host: &H, fir: ExprRef) -> Option<DataFlowVariable> {
        let flow = self.current_smart_cast_position.as_ref()?;
        flow.get_variable(host, fir, &mut |f, v, _| self.unwrap_variable_if_stable(host, f, v))
    }

    // ----------------------------------- Named function -----------------------------------

    fn is_default_accessor<H: DfaHost + ?Sized>(host: &H, function: DeclKey) -> bool {
        matches!(&hir_decl(host.hir_file(), function).kind, DeclKind::PropertyAccessor(a) if a.is_default)
    }

    pub fn enter_function<H: DfaHost + ?Sized>(&mut self, host: &mut H, function: DeclKey) {
        if Self::is_default_accessor(host, function) {
            return;
        }
        let is_anonymous = matches!(hir_decl(host.hir_file(), function).kind, DeclKind::AnonymousFunction(_));
        let invocation_kind = if is_anonymous { host.invocation_kind(function) } else { None };
        let assigned_inside = self.variable_assignment_analyzer.enter_function(host.hir_file(), function, is_anonymous && is_in_place(invocation_kind));
        let (local_node, enter_node) = if is_anonymous {
            (None, self.graph_builder.enter_anonymous_function(&*host, function))
        } else {
            self.graph_builder.enter_function(&*host, function)
        };
        if let Some(n) = local_node {
            self.merge_incoming_flow(host, n, None);
        }
        self.merge_incoming_flow(
            host,
            enter_node,
            Some(&mut |a, host, _, flow| {
                if is_anonymous {
                    // Anonymous functions which can be revisited are treated as repeatable statements.
                    if invocation_kind.is_none_or(|k| k.can_be_revisited()) {
                        a.enter_repeatable_statement(host, flow, &assigned_inside);
                    }
                    if let Some(parent) = host.lambda_argument_parent(function) {
                        a.process_conditional_contract(host, flow, parent, None, Some(function));
                    }
                }
            }),
        );
    }

    pub fn exit_function<H: DfaHost + ?Sized>(&mut self, host: &mut H, function: DeclKey) -> Option<GraphId> {
        if Self::is_default_accessor(host, function) {
            return None;
        }
        self.variable_assignment_analyzer.exit_function();
        let (node, graph) = self.graph_builder.exit_function(function);
        self.merge_incoming_flow(host, node, None);
        self.reset_smart_cast_position(host);
        Some(graph)
    }

    // ----------------------------------- Anonymous function -----------------------------------

    pub fn enter_anonymous_function_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef, function: DeclKey) {
        let (expression_node, capture_node) = self.graph_builder.enter_anonymous_function_expression(expr, function);
        if let Some(n) = capture_node {
            self.merge_incoming_flow(host, n, None);
        }
        if let Some(n) = expression_node {
            self.merge_incoming_flow(host, n, None);
        }
    }

    // ----------------------------------- Files -----------------------------------

    pub fn enter_file<H: DfaHost + ?Sized>(&mut self, host: &mut H, build_graph: bool) {
        let file = host.file_id();
        if let Some(n) = self.graph_builder.enter_file(file, build_graph) {
            self.merge_incoming_flow(host, n, None);
        }
    }

    pub fn exit_file<H: DfaHost + ?Sized>(&mut self, host: &mut H) -> Option<GraphId> {
        let (node, graph) = self.graph_builder.exit_file(&*host);
        match node {
            Some(n) => self.merge_incoming_flow(host, n, None),
            None => self.reset_smart_cast_position(host),
        }
        graph
    }

    // ----------------------------------- Classes -----------------------------------

    pub fn enter_class<H: DfaHost + ?Sized>(&mut self, host: &mut H, class: DeclKey, build_graph: bool) {
        let (outer, enter) = self.graph_builder.enter_class(&*host, class, build_graph);
        if let Some(n) = outer {
            self.merge_incoming_flow(host, n, None);
        }
        if let Some(n) = enter {
            self.merge_incoming_flow(host, n, None);
        }
        let is_anonymous = matches!(hir_decl(host.hir_file(), class).kind, DeclKind::AnonymousObject(_));
        self.variable_assignment_analyzer.enter_class(host.hir_file(), class, is_anonymous);
    }

    /// `exitClass`; the member graph is registered as the class' graph.
    pub fn exit_class<H: DfaHost + ?Sized>(&mut self, host: &mut H, class: DeclKey) -> Option<CfgExitClassResult> {
        self.variable_assignment_analyzer.exit_class();
        let result = self.graph_builder.exit_class(&*host);
        if let Some(r) = &result {
            if let Some(s) = r.static_graph {
                let (enter, exit) = (self.cfg().graph(s).enter_node, self.cfg().graph(s).exit_node);
                self.merge_incoming_flow(host, enter, None);
                self.merge_incoming_flow(host, exit, None);
            }
            let exit = self.cfg().graph(r.member_graph).exit_node;
            self.merge_incoming_flow(host, exit, None);
            self.graph_builder.register_class_graph(class, r.member_graph);
        }
        if result.as_ref().is_none_or(|r| !self.cfg().is_union(self.cfg().graph(r.member_graph).exit_node)) {
            self.reset_smart_cast_position(host); // to state before class initialization
        }
        result
    }

    pub fn enter_enum_entry<H: DfaHost + ?Sized>(&mut self, host: &mut H, entry: DeclKey) {
        let n = self.graph_builder.enter_enum_entry(&*host, entry);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_enum_entry<H: DfaHost + ?Sized>(&mut self, host: &mut H, entry: DeclKey) -> GraphId {
        let (n, g) = self.graph_builder.exit_enum_entry(entry);
        self.merge_incoming_flow(host, n, None);
        g
    }

    pub fn exit_anonymous_object_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef, class: DeclKey) {
        let n = self.graph_builder.exit_anonymous_object_expression(expr, class);
        self.merge_incoming_flow(host, n, None);
    }

    // ----------------------------------- Value parameters -----------------------------------

    pub fn enter_value_parameter<H: DfaHost + ?Sized>(&mut self, host: &mut H, parameter: DeclKey) {
        if let Some((outer, inner)) = self.graph_builder.enter_value_parameter(&*host, parameter) {
            self.merge_incoming_flow(host, outer, None);
            self.merge_incoming_flow(host, inner, None);
        }
    }

    pub fn exit_value_parameter<H: DfaHost + ?Sized>(&mut self, host: &mut H, parameter: DeclKey) -> Option<GraphId> {
        let (inner, outer, g) = self.graph_builder.exit_value_parameter(&*host, parameter)?;
        self.merge_incoming_flow(host, inner, None);
        self.merge_incoming_flow(host, outer, None);
        Some(g)
    }

    // ----------------------------------- Property / field -----------------------------------

    pub fn enter_property<H: DfaHost + ?Sized>(&mut self, host: &mut H, property: DeclKey) {
        if let Some(n) = self.graph_builder.enter_property(&*host, property) {
            self.merge_incoming_flow(host, n, None);
        }
    }

    pub fn exit_property<H: DfaHost + ?Sized>(&mut self, host: &mut H, property: DeclKey) -> Option<GraphId> {
        let (n, g) = self.graph_builder.exit_property(&*host, property)?;
        self.merge_incoming_flow(host, n, None);
        Some(g)
    }

    pub fn enter_field<H: DfaHost + ?Sized>(&mut self, host: &mut H, field: DeclKey) {
        if let Some(n) = self.graph_builder.enter_field(&*host, field) {
            self.merge_incoming_flow(host, n, None);
        }
    }

    pub fn exit_field<H: DfaHost + ?Sized>(&mut self, host: &mut H, field: DeclKey) -> Option<GraphId> {
        let (n, g) = self.graph_builder.exit_field(&*host, field)?;
        self.merge_incoming_flow(host, n, None);
        Some(g)
    }

    // ----------------------------------- Delegate -----------------------------------

    pub fn enter_delegate_expression(&mut self) {
        self.graph_builder.enter_delegate_expression();
    }

    pub fn exit_delegate_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let layer = self.graph_builder.exit_delegate_expression(&*host, expr);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(host, layer.value, None);
    }

    // ----------------------------------- Block -----------------------------------

    pub fn enter_block<H: DfaHost + ?Sized>(&mut self, host: &mut H, block: ExprRef) {
        let n = self.graph_builder.enter_block(block);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_block<H: DfaHost + ?Sized>(&mut self, host: &mut H, block: ExprRef) {
        let n = self.graph_builder.exit_block(block);
        self.merge_incoming_flow(host, n, None);
    }

    // ----------------------------------- Operator call -----------------------------------

    /// `exitTypeOperatorCall`: `conversion_type` is `conversionTypeRef.coneType`.
    pub fn exit_type_operator_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef, op: TypeOperator, argument: ExprRef, conversion_type: TypeId) {
        let n = self.graph_builder.exit_type_operator_call(call);
        self.merge_incoming_flow(host, n, Some(&mut |a, host, _, flow| a.add_type_operator_statements(host, flow, call, op, argument, conversion_type)));
    }

    fn add_type_operator_statements<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        call: ExprRef,
        op: TypeOperator,
        argument: ExprRef,
        ty: TypeId,
    ) {
        let Some(operand) = self.remember_variable_if_used_or_real(&*host, flow, argument) else { return };
        let siblings = {
            let expanded = host.type_context().fully_expanded_type(ty);
            expanded.class_id().map(|c| host.sealed_siblings(c)).filter(|s| !s.is_empty())
        };
        let can_be_null = host.type_context().can_be_null(ty, false);
        let expression = DataFlowVariable::Synthetic(call);
        match op {
            TypeOperator::Is | TypeOperator::NotIs => {
                let is_type = op == TypeOperator::Is;
                if ty == standard_types().nullable_nothing {
                    // x is Nothing? <=> x == null
                    self.process_eq_null(host, flow, call, argument, is_type, None);
                } else if ty == standard_types().any {
                    // x is Any <=> x != null
                    self.process_eq_null(host, flow, call, argument, !is_type, None);
                } else {
                    let is_stmt = eq_bool(&expression, is_type);
                    let not_is_stmt = eq_bool(&expression, !is_type);
                    if let DataFlowVariable::Real(r) = &operand {
                        LogicSystem::add_implication(flow, implies(is_stmt.clone(), Statement::Type(type_eq(&operand, ty))));
                        LogicSystem::add_implication(flow, implies(not_is_stmt.clone(), Statement::Type(type_not_eq(&operand, ty))));
                        if let Some(s) = &siblings {
                            LogicSystem::add_implication(flow, implies(is_stmt.clone(), Statement::Type(value_not_eq_symbols(r, s))));
                        }
                    }
                    if !can_be_null {
                        // x is (T & Any) => x != null
                        LogicSystem::add_implication(flow, implies(is_stmt, Statement::Operation(not_eq_null(&operand))));
                    } else if tu::is_marked_nullable(ty) {
                        // x !is T? => x != null
                        LogicSystem::add_implication(flow, implies(not_is_stmt, Statement::Operation(not_eq_null(&operand))));
                    } // else probably a type parameter: which implication is correct depends on instantiation
                }
            }
            TypeOperator::As => {
                if let DataFlowVariable::Real(r) = &operand {
                    self.add_type_statement(host, flow, &type_eq(&operand, ty));
                    if let Some(s) = &siblings {
                        self.add_type_statement(host, flow, &value_not_eq_symbols(r, s));
                    }
                }
                if !can_be_null {
                    self.commit_operation_statement(host, flow, &not_eq_null(&operand));
                } else {
                    LogicSystem::add_implication(flow, implies(not_eq_null(&expression), Statement::Operation(not_eq_null(&operand))));
                    LogicSystem::add_implication(flow, implies(eq_null(&expression), Statement::Operation(eq_null(&operand))));
                }
            }
            TypeOperator::SafeAs => {
                let not_null = not_eq_null(&expression);
                LogicSystem::add_implication(flow, implies(not_null.clone(), Statement::Operation(not_eq_null(&operand))));
                if let DataFlowVariable::Real(r) = &operand {
                    LogicSystem::add_implication(flow, implies(not_null.clone(), Statement::Type(type_eq(&operand, ty))));
                    if let Some(s) = &siblings {
                        LogicSystem::add_implication(flow, implies(not_null, Statement::Type(value_not_eq_symbols(r, s))));
                    }
                }
            }
        }
    }

    pub fn exit_comparison_expression_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_comparison_expression(expr);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn enter_equality_operator_call(&mut self) {
        self.graph_builder.enter_call(&[]);
    }

    pub fn exit_equality_operator_lhs(&mut self) {
        self.graph_builder.exit_equality_operator_lhs();
    }

    pub fn exit_equality_operator_call<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        call: ExprRef,
        op: EqualityOperator,
        left: ExprRef,
        right: ExprRef,
        call_completed: bool,
    ) {
        let layer = self.graph_builder.exit_equality_operator_call(&*host, call, call_completed);
        let (lhs_exit_node, node) = layer.value;
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        let is_eq = matches!(op, EqualityOperator::Eq | EqualityOperator::Identity);
        // `when (true) { s != null -> ... }`: the subject can only be the lhs.
        let left_unwrapped = match host.shape(left) {
            ExprShape::WhenSubject { subject: Some(s), .. } => s,
            _ => left,
        };
        let left_const = match host.shape(left_unwrapped) {
            ExprShape::Literal(c) => Some(c),
            _ => None,
        };
        let right_const = match host.shape(right) {
            ExprShape::Literal(c) => Some(c),
            _ => None,
        };
        let left_is_null_const = left_const == Some(LiteralConst::Null);
        let right_is_null_const = right_const == Some(LiteralConst::Null);
        let left_is_null = left_is_null_const || tu::is_nullable_nothing(host.type_of(left)) && !right_is_null_const;
        let right_is_null = right_is_null_const || tu::is_nullable_nothing(host.type_of(right)) && !left_is_null_const;
        let lhs_exit_flow = self.cfg().flow(lhs_exit_node).clone();
        self.merge_incoming_flow(
            host,
            node,
            Some(&mut |a, host, _, flow| {
                if left_is_null || left_const.is_some() || right_is_null || right_const.is_some() {
                    if left_is_null {
                        a.process_eq_null(host, flow, call, right, is_eq, Some(&lhs_exit_flow));
                    } else if let Some(c) = left_const {
                        a.process_eq_const(host, flow, call, right, left_unwrapped, c, is_eq, true);
                    }
                    if right_is_null {
                        a.process_eq_null(host, flow, call, left, is_eq, Some(&lhs_exit_flow));
                    } else if let Some(c) = right_const {
                        a.process_eq_const(host, flow, call, left, right, c, is_eq, false);
                    }
                } else {
                    a.process_eq(host, flow, &lhs_exit_flow, call, left, right, op);
                }
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn process_eq_const<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        expression: ExprRef,
        operand: ExprRef,
        const_expr: ExprRef,
        constant: LiteralConst,
        is_eq: bool,
        const_is_left: bool,
    ) {
        if constant == LiteralConst::Null {
            return self.process_eq_null(host, flow, expression, operand, is_eq, None);
        }
        let Some(operand_variable) = self.remember_variable_if_used_or_real(&*host, flow, operand) else { return };
        let expression_variable = DataFlowVariable::Synthetic(expression);
        let operand_type = host.type_of(operand);
        match constant {
            LiteralConst::Bool(expected) if is_boolean_or_nullable_boolean(operand_type) => {
                LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Operation(eq_bool(&operand_variable, expected))));
                if is_boolean(operand_type) {
                    LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, !is_eq), Statement::Operation(eq_bool(&operand_variable, !expected))));
                }
                if let DataFlowVariable::Real(r) = &operand_variable {
                    LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, !is_eq), Statement::Type(value_not_eq_bool(r, expected))));
                }
            }
            _ => {
                // expression == non-null const -> expression != null
                LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Operation(not_eq_null(&operand_variable))));
            }
        }
        // We can imply type information if the constant is the left operand and is a supported primitive type.
        if operand_variable.is_real() && const_is_left && is_smartcast_primitive(host.type_of(const_expr)) {
            LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Type(type_eq(&operand_variable, host.type_of(const_expr)))));
        }
    }

    fn process_eq_null<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        expression: ExprRef,
        operand: ExprRef,
        is_eq: bool,
        lhs_exit_flow: Option<&PersistentFlow>,
    ) {
        let Some(operand_variable) = self.remember_variable_if_used_or_real(&*host, flow, operand) else { return };
        if let (DataFlowVariable::Real(r), Some(lhs)) = (&operand_variable, lhs_exit_flow) {
            if !LogicSystem::is_same_value_in(lhs, flow, r) {
                return;
            }
        }
        let expression_variable = DataFlowVariable::Synthetic(expression);
        LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Operation(eq_null(&operand_variable))));
        LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, !is_eq), Statement::Operation(not_eq_null(&operand_variable))));
    }

    #[allow(clippy::too_many_arguments)]
    fn process_eq<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        lhs_exit_flow: &PersistentFlow,
        expression: ExprRef,
        left: ExprRef,
        right: ExprRef,
        op: EqualityOperator,
    ) {
        // Only consider the LHS variable if it has not been reassigned in the RHS.
        let left_variable = self.remember_variable_if_used_or_real(&*host, flow, left).filter(|_| self.is_same_value_in(&*host, lhs_exit_flow, left, flow));
        let right_variable = self.remember_variable_if_used_or_real(&*host, flow, right);
        if left_variable.is_none() && right_variable.is_none() {
            return;
        }
        let expression_variable = DataFlowVariable::Synthetic(expression);
        let is_eq = matches!(op, EqualityOperator::Eq | EqualityOperator::Identity);
        let features = host.features();
        let ctx = host.type_context();
        let left_type = host.type_of(left);
        let right_type = host.type_of(right);

        // processEqNotNullContracts
        let can_be_null_considering_legacy = |t: TypeId| -> bool {
            if tu::is_marked_nullable(t) {
                true
            } else if !ctx.can_be_null(t, false) {
                false
            } else if t.is_flexible() && !ctx.can_be_null(t.lower_bound_if_flexible(), false) {
                features.prohibit_not_null_smart_casts_based_on_flexible_components_in_equalities
            } else {
                features.prohibit_illegal_not_null_smart_casts_in_equalities
            }
        };
        let left_nullable = can_be_null_considering_legacy(left_type);
        let right_nullable = can_be_null_considering_legacy(right_type);
        if left_nullable != right_nullable {
            let nullable = if left_nullable { &left_variable } else { &right_variable };
            if let Some(v) = nullable {
                LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Operation(not_eq_null(v))));
            }
        }

        // processEqContractsBasedOnPrimitiveEquals
        if !(tu::is_marked_nullable(left_type) && tu::is_marked_nullable(right_type)) {
            let safe = match op {
                EqualityOperator::Eq | EqualityOperator::NotEq => host.equals_is_safe_for_smart_cast(left_type),
                _ => true,
            };
            for (a_operand, a_var, b_type) in [(left, &left_variable, right_type), (right, &right_variable, left_type)] {
                let Some(a_var @ DataFlowVariable::Real(_)) = a_var else { continue };
                if !safe {
                    continue;
                }
                if !tu::contains(b_type, &mut |t| matches!(t.kind(), TypeKind::TypeVariable { .. })) {
                    LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Type(type_eq(a_var, b_type))));
                } else {
                    let e = unwrap_smartcast_expression(&*host, a_operand);
                    host.report_smartcast_to_type_variable(e);
                }
            }
        }

        // processEqContractBasedOnEqualityBound
        if features.strict_equals {
            if let Some(v @ DataFlowVariable::Real(_)) = &right_variable {
                if let Some(bound) = host.equality_bound_type(left_type) {
                    LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Type(type_eq(v, bound))));
                }
            }
        }

        // processEqContractsForExhaustiveness
        for (variable, other) in [(&left_variable, right), (&right_variable, left)] {
            let Some(DataFlowVariable::Real(r)) = variable else { continue };
            let other = unwrap_smartcast_expression(&*host, other);
            let symbol = match host.shape(other) {
                ExprShape::Resolvable { callee: Some(c), is_property_access: true, .. } if c.is_singleton => Some(c.symbol),
                ExprShape::ResolvedQualifier { singleton_object, .. } => singleton_object,
                _ => None,
            };
            let Some(symbol) = symbol else { continue };
            LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, !is_eq), Statement::Type(value_not_eq_symbols(r, &[symbol]))));
            let siblings = match symbol {
                DfaSymbol::Callable(c) => host.enum_siblings(c),
                DfaSymbol::Class(c) => host.sealed_siblings(c.class_id()),
                DfaSymbol::ExtensionReceiver(_) => Vec::new(),
            };
            if !siblings.is_empty() {
                LogicSystem::add_implication(flow, implies(eq_bool(&expression_variable, is_eq), Statement::Type(value_not_eq_symbols(r, &siblings))));
            }
        }
    }

    // ----------------------------------- Jump -----------------------------------

    pub fn enter_jump(&mut self, target: JumpTarget) {
        self.graph_builder.enter_jump(target);
    }

    pub fn exit_jump<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef, target: JumpTarget) {
        let n = self.graph_builder.exit_jump(expr, target);
        self.merge_incoming_flow(host, n, None);
    }

    // ----------------------------------- Check not null call -----------------------------------

    pub fn enter_check_not_null_call(&mut self) {
        self.graph_builder.enter_call(&[]);
    }

    pub fn exit_check_not_null_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef, argument: ExprRef, call_completed: bool) {
        let layer = self.graph_builder.exit_check_not_null_call(&*host, call, call_completed);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(
            host,
            layer.value,
            Some(&mut |a, host, _, flow| {
                if host.resolved_type(argument).is_some_and(tu::is_dynamic) {
                    return;
                }
                let Some(v) = a.remember_variable_if_used_or_real(&*host, flow, argument) else { return };
                a.commit_operation_statement(host, flow, &not_eq_null(&v));
            }),
        );
    }

    // ----------------------------------- When -----------------------------------

    pub fn enter_when_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, when_expr: ExprRef) {
        let n = self.graph_builder.enter_when_expression(when_expr);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn enter_when_branch_condition<H: DfaHost + ?Sized>(&mut self, host: &mut H, branch: BranchRef, is_else: bool) {
        let n = self.graph_builder.enter_when_branch_condition(branch, is_else);
        self.merge_when_branch_entry_flow(host, n);
    }

    fn merge_when_branch_entry_flow<H: DfaHost + ?Sized>(&mut self, host: &mut H, n: NodeId) {
        let previous = match self.cfg().node(n).previous_nodes.as_slice() {
            [p] => match self.cfg().kind(*p) {
                NodeKind::WhenBranchConditionExit { branch } => self.branch_conditions.get(branch).copied(),
                _ => None,
            },
            _ => None,
        };
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, _, flow| {
                let Some(previous_condition) = previous else { return };
                if !is_boolean(host.type_of(previous_condition)) {
                    return;
                }
                let Some(v) = a.get_known_variable_if_used(&*host, flow, previous_condition) else { return };
                a.commit_operation_statement(host, flow, &eq_bool(&v, false));
            }),
        );
    }

    pub fn exit_when_branch_condition<H: DfaHost + ?Sized>(&mut self, host: &mut H, branch: BranchRef, condition: ExprRef) {
        self.branch_conditions.insert(branch, condition);
        let (condition_exit, result_enter) = self.graph_builder.exit_when_branch_condition(branch);
        self.merge_incoming_flow(host, condition_exit, None);
        self.merge_incoming_flow(
            host,
            result_enter,
            Some(&mut |a, host, _, flow| {
                // If the condition is invalid, don't generate smart casts to Any or Boolean.
                if is_boolean(host.type_of(condition)) {
                    let Some(v) = a.get_known_variable_if_used(&*host, flow, condition) else { return };
                    a.commit_operation_statement(host, flow, &eq_bool(&v, true));
                }
            }),
        );
    }

    pub fn exit_when_branch_result<H: DfaHost + ?Sized>(&mut self, host: &mut H, branch: BranchRef) {
        let n = self.graph_builder.exit_when_branch_result(branch);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_when_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, when_expr: ExprRef, is_properly_exhaustive: bool, call_completed: bool) {
        let layer = self.graph_builder.exit_when_expression(&*host, when_expr, is_properly_exhaustive, call_completed);
        let (exit, synthetic_else) = layer.value;
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        if let Some(e) = synthetic_else {
            self.merge_when_branch_entry_flow(host, e);
        }
        self.merge_incoming_flow(host, exit, None);
    }

    pub fn exit_when_subject_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_when_subject_expression(expr);
        self.merge_incoming_flow(host, n, None);
    }

    // ----------------------------------- While Loop -----------------------------------

    pub fn enter_while_loop<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef, key: LoopKey, condition: ExprRef) {
        let assigned_inside = self.variable_assignment_analyzer.enter_loop(host.hir_file(), key);
        let (enter, cond_enter) = self.graph_builder.enter_while_loop(loop_, condition);
        self.merge_incoming_flow(host, enter, None);
        self.merge_incoming_flow(host, cond_enter, Some(&mut |a, host, _, flow| a.enter_repeatable_statement(host, flow, &assigned_inside)));
    }

    pub fn exit_while_loop_condition<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef, condition: ExprRef, condition_value: Option<bool>) {
        let (cond_exit, block_enter) = self.graph_builder.exit_while_loop_condition(loop_, condition, condition_value);
        self.merge_incoming_flow(host, cond_exit, None);
        self.merge_incoming_flow(
            host,
            block_enter,
            Some(&mut |a, host, _, flow| {
                if is_boolean(host.type_of(condition)) {
                    let Some(v) = a.get_known_variable_if_used(&*host, flow, condition) else { return };
                    a.commit_operation_statement(host, flow, &eq_bool(&v, true));
                }
            }),
        );
    }

    pub fn exit_while_loop<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef) {
        let assigned_inside = self.variable_assignment_analyzer.exit_loop();
        let (cond_enter, block_exit, exit) = self.graph_builder.exit_while_loop(loop_);
        self.merge_incoming_flow(host, block_exit, None);
        self.merge_incoming_flow(
            host,
            exit,
            Some(&mut |a, host, path, flow| {
                a.process_while_loop_exit(host, path, flow, exit, cond_enter, &assigned_inside);
                let cond_exit = a.cfg().node(exit).previous_nodes[0];
                a.process_loop_exit(host, flow, exit, cond_exit);
            }),
        );
    }

    fn process_while_loop_exit<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        path: FlowPath,
        flow: &mut MutableFlow,
        node: NodeId,
        cond_enter: NodeId,
        reassigned: &[DeclKey],
    ) {
        if reassigned.is_empty() {
            return;
        }
        // Back jumps to `cond_enter` were added after its flow was computed (which erased all
        // information about reassigned variables); restore type information for the code after the loop.
        let cond_enter_flow = self.get_flow(cond_enter, path);
        let enter_and_continue: Vec<PersistentFlow> = self.cfg().previous_live_nodes(cond_enter).into_iter().map(|n| self.get_flow(n, path)).collect();
        let exit_and_break: Vec<PersistentFlow> = self.cfg().previous_live_nodes(node).into_iter().map(|n| self.get_flow(n, path)).collect();
        'vars: for d in reassigned {
            let Some(variable) = self.get_local(&*host, flow, *d, false) else { continue };
            let variable = DataFlowVariable::Real(variable);
            let mut to_add_parts = Vec::new();
            for f in &enter_and_continue {
                match f.get_type_statement(&variable) {
                    Some(s) => push_unique(&mut to_add_parts, s),
                    None => continue 'vars,
                }
            }
            let Some(to_add) = LogicSystem::or(&*host, &to_add_parts).filter(|s| s.is_not_empty()) else { continue };
            let mut parts = Vec::new();
            for f in &exit_and_break {
                let at_exit = f.get_type_statement(&variable);
                let s = if LogicSystem::is_same_value_in(&cond_enter_flow, f, variable.as_real().unwrap()) {
                    LogicSystem::and(at_exit.as_ref(), &to_add)
                } else {
                    match at_exit {
                        Some(s) => s,
                        None => continue 'vars,
                    }
                };
                push_unique(&mut parts, s);
            }
            let Some(new_statement) = LogicSystem::or(&*host, &parts) else { continue };
            self.add_type_statement(host, flow, &new_statement);
        }
    }

    fn process_loop_exit<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, node: NodeId, cond_exit: NodeId) {
        if self.cfg().is_dead(cond_exit) || self.cfg().node(node).previous_nodes.iter().filter(|p| !self.cfg().is_dead(**p)).count() > 1 {
            return;
        }
        let NodeKind::LoopConditionExit { condition, .. } = *self.cfg().kind(cond_exit) else { return };
        if is_boolean(host.type_of(condition)) {
            let Some(v) = self.get_known_variable_if_used(&*host, flow, condition) else { return };
            self.commit_operation_statement(host, flow, &eq_bool(&v, false));
        }
    }

    fn enter_repeatable_statement<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, reassigned: &[DeclKey]) {
        for d in reassigned {
            let Some(variable) = self.get_local(&*host, flow, *d, false) else { continue };
            let index = self.new_assignment_index();
            LogicSystem::record_new_assignment(flow, &variable, index);
        }
    }

    // ----------------------------------- Do while Loop -----------------------------------

    pub fn enter_do_while_loop<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef, key: LoopKey, condition: ExprRef) {
        let assigned_inside = self.variable_assignment_analyzer.enter_loop(host.hir_file(), key);
        let (enter, block_enter) = self.graph_builder.enter_do_while_loop(loop_, condition);
        self.merge_incoming_flow(host, enter, Some(&mut |a, host, _, flow| a.enter_repeatable_statement(host, flow, &assigned_inside)));
        self.merge_incoming_flow(host, block_enter, None);
    }

    pub fn enter_do_while_loop_condition<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef) {
        let (block_exit, cond_enter) = self.graph_builder.enter_do_while_loop_condition(loop_);
        self.merge_incoming_flow(host, block_exit, None);
        self.merge_incoming_flow(host, cond_enter, None);
    }

    pub fn exit_do_while_loop<H: DfaHost + ?Sized>(&mut self, host: &mut H, loop_: LoopRef, condition: ExprRef, condition_value: Option<bool>) {
        self.variable_assignment_analyzer.exit_loop();
        let (cond_exit, exit) = self.graph_builder.exit_do_while_loop(loop_, condition, condition_value);
        self.merge_incoming_flow(host, cond_exit, None);
        self.merge_incoming_flow(host, exit, Some(&mut |a, host, _, flow| a.process_loop_exit(host, flow, exit, cond_exit)));
    }

    // ----------------------------------- Try-catch-finally -----------------------------------

    pub fn enter_try_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, try_expr: ExprRef, catch_count: u32, has_finally: bool) {
        let (enter, main_enter) = self.graph_builder.enter_try_expression(try_expr, catch_count, has_finally);
        self.merge_incoming_flow(host, enter, None);
        self.merge_incoming_flow(host, main_enter, None);
    }

    pub fn exit_try_main_block<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.exit_try_main_block();
        self.merge_incoming_flow(host, n, None);
    }

    pub fn enter_catch_clause<H: DfaHost + ?Sized>(&mut self, host: &mut H, catch: CatchRef) {
        let n = self.graph_builder.enter_catch_clause(catch);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_catch_clause<H: DfaHost + ?Sized>(&mut self, host: &mut H, catch: CatchRef) {
        let n = self.graph_builder.exit_catch_clause(catch);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn enter_finally_block<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.enter_finally_block();
        self.merge_incoming_flow(host, n, None);
        self.create_alternate_flows(host, n);
    }

    pub fn exit_finally_block<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.exit_finally_block();
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_try_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, call_completed: bool) {
        let layer = self.graph_builder.exit_try_expression(&*host, call_completed);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(host, layer.value, None);
    }

    // ----------------------------------- Resolvable call -----------------------------------

    pub fn exit_qualified_access_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_qualified_access_expression(&*host, expr);
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, _, flow| {
                a.process_conditional_contract(host, flow, expr, None, None);
                // processBackingFieldAccess
                if let Some(t) = host.explicit_backing_field_type(expr) {
                    if let Some(v) = a.remember_variable(&*host, flow, expr) {
                        a.add_type_statement(host, flow, &type_eq(&v, t));
                    }
                }
                // processEqualsParameterAccess
                if host.features().strict_equals {
                    if let Some(t) = host.equality_bound_type_of_parameter_access(expr) {
                        if let Some(v) = a.remember_variable(&*host, flow, expr) {
                            a.add_type_statement(host, flow, &type_eq(&v, t));
                        }
                    }
                }
            }),
        );
    }

    pub fn exit_smart_cast_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_smart_cast_expression(expr);
        self.merge_incoming_flow(host, n, None);
    }

    fn safe_call_operation_statement(kind: SafeCallKind, v: &DataFlowVariable) -> OperationStatement {
        match kind {
            SafeCallKind::NullSafe => not_eq_null(v),
            SafeCallKind::ErrorSafe => is_nullable_non_error(v),
        }
    }

    pub fn enter_safe_call_after_null_check<H: DfaHost + ?Sized>(&mut self, host: &mut H, safe_call: ExprRef, receiver: ExprRef, kind: SafeCallKind) {
        let n = self.graph_builder.enter_safe_call(safe_call);
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, _, flow| {
                let Some(v) = a.remember_variable_if_used_or_real(&*host, flow, receiver) else { return };
                a.commit_operation_statement(host, flow, &Self::safe_call_operation_statement(kind, &v));
            }),
        );
    }

    pub fn exit_safe_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, safe_call: ExprRef, kind: SafeCallKind) {
        let layer = self.graph_builder.exit_safe_call(&*host);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        let node = layer.value;
        self.merge_incoming_flow(
            host,
            node,
            Some(&mut |a, host, path, flow| {
                // With one previous node, this is the LHS of `a?.b ?: c` and the flow already assumes `b` executed.
                if a.cfg().node(node).previous_nodes.len() < 2 {
                    return;
                }
                // If the result is non-null, then `b` executed, so `a` is not null and statements from `b` hold.
                let Some(expression_variable) = a.remember_variable(&*host, flow, safe_call) else { return };
                let last_prev = *a.cfg().node(node).previous_nodes.last().unwrap();
                let previous_flow = a.get_flow(last_prev, path);
                a.add_all_conditionally_from(host, flow, Self::safe_call_operation_statement(kind, &expression_variable), &previous_flow);
                // Implications about the selector expand to the whole safe call (except `== null` for `?.`).
                if let Some(imps) = previous_flow.get_implications(&expression_variable) {
                    for i in imps.iter() {
                        if i.condition.operation != Operation::EqNull || kind != SafeCallKind::NullSafe {
                            LogicSystem::add_implication(flow, i.clone());
                        }
                    }
                }
            }),
        );
    }

    pub fn exit_resolved_qualifier_node<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_resolved_qualifier_node(expr);
        self.merge_incoming_flow(host, n, None);
    }

    /// `enterCallArguments`: `lambdas` are the anonymous functions among the arguments
    /// (`unwrapAnonymousFunctionExpression`).
    pub fn enter_call_arguments<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef, is_function_call: bool, lambdas: &[DeclKey]) {
        self.graph_builder.enter_call(lambdas);
        let call_node = host.source_node(call);
        self.variable_assignment_analyzer.enter_function_call(host.hir_file(), call_node, lambdas);
        if let Some(n) = self.graph_builder.enter_call_arguments(call, is_function_call, lambdas) {
            self.merge_incoming_flow(host, n, None);
        }
    }

    pub fn exit_call_arguments<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let (split, exit) = self.graph_builder.exit_call_arguments();
        if let Some(s) = split {
            self.merge_incoming_flow(host, s, None);
        }
        if let Some(e) = exit {
            self.merge_incoming_flow(host, e, None);
            // Reset implicit receivers to their state before call arguments but after the explicit receiver.
            let receiver_exit = self.cfg().node(e).explicit_receiver_exit_node.expect("explicit receiver exit node");
            let flow = self.cfg().flow(receiver_exit).clone();
            self.reset_smart_cast_position_to(host, Some(flow));
        }
    }

    pub fn exit_call_explicit_receiver(&mut self) {
        self.graph_builder.exit_call_explicit_receiver();
    }

    pub fn enter_function_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef) {
        let n = self.graph_builder.enter_function_call(call);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_function_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef, is_function_call: bool, call_completed: bool) {
        self.variable_assignment_analyzer.exit_function_call(call_completed);
        let layer = self.graph_builder.exit_function_call(&*host, call, is_function_call, call_completed);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        let node = layer.value;
        self.merge_incoming_flow(
            host,
            node,
            Some(&mut |a, host, _, flow| {
                let enter = a.cfg().node(node).previous_nodes.iter().copied().filter(|p| matches!(a.cfg().kind(*p), NodeKind::FunctionCallEnter { .. })).collect::<Vec<_>>();
                let call_args_exit = if enter.len() == 1 { Some(a.cfg().flow(enter[0]).clone()) } else { None };
                a.process_conditional_contract(host, flow, call, call_args_exit.as_ref(), None);
            }),
        );
    }

    pub fn exit_delegated_constructor_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef, call_completed: bool) {
        self.variable_assignment_analyzer.exit_function_call(call_completed);
        let layer = self.graph_builder.exit_delegated_constructor_call(&*host, call, call_completed);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(host, layer.value, None);
    }

    pub fn enter_string_concatenation_call(&mut self) {
        self.graph_builder.enter_call(&[]);
    }

    pub fn exit_string_concatenation_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, call: ExprRef) {
        let layer = self.graph_builder.exit_string_concatenation_call(&*host, call);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(host, layer.value, None);
    }

    /// `processConditionalContract`; `target_lambda` is the lambda being entered (only `holdsIn`
    /// contracts are processed then).
    fn process_conditional_contract<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        call: ExprRef,
        call_args_exit: Option<&PersistentFlow>,
        target_lambda: Option<DeclKey>,
    ) {
        let Some(info) = host.call_contract_info(call) else { return };
        if let Some(receiver) = info.boolean_not_receiver {
            // Special hardcoded contract for Boolean.not(): returns(true) implies (this == false) ...
            return self.exit_boolean_not(host, flow, call, receiver);
        }
        if let Some((argument, bound)) = info.direct_equals {
            if host.features().strict_equals {
                if let Some(v @ DataFlowVariable::Real(_)) = self.remember_variable_if_used_or_real(&*host, flow, argument) {
                    LogicSystem::add_implication(flow, implies(eq_bool(&DataFlowVariable::Synthetic(call), true), Statement::Type(type_eq(&v, bound))));
                }
            }
        }
        let Some(contract) = info.contract.clone() else { return };
        let Some(arguments) = info.ordered_arguments.clone() else { return };

        // `-1` because `orderedArguments` adds the receiver to the list.
        let index_of_lambda_argument: i32 = match target_lambda {
            None => -1,
            Some(l) => arguments.iter().position(|a| a.is_some_and(|a| host.shape(a) == ExprShape::AnonymousFunction(l))).map_or(-2, |i| i as i32 - 1),
        };
        let mut conditional_effects = Vec::new();
        let mut conditional_returns = Vec::new();
        let mut holds_in = Vec::new();
        for e in &contract.effects {
            match e {
                EffectDeclaration::Conditional { effect, condition } if target_lambda.is_none() => conditional_effects.push((effect, condition)),
                EffectDeclaration::ConditionalReturns { arguments_condition, returns_effect } if target_lambda.is_none() => {
                    conditional_returns.push((arguments_condition, returns_effect))
                }
                EffectDeclaration::HoldsIn { arguments_condition, parameter_index } if target_lambda.is_some() && *parameter_index == index_of_lambda_argument => {
                    holds_in.push(arguments_condition)
                }
                _ => {}
            }
        }
        if conditional_effects.is_empty() && conditional_returns.is_empty() && holds_in.is_empty() {
            return;
        }
        let vars_for_conditional: Vec<Option<DataFlowVariable>> =
            arguments.iter().map(|a| a.and_then(|a| self.remember_variable_if_used_or_real(&*host, flow, a))).collect();
        let all_vars: Vec<Option<DataFlowVariable>> = arguments.iter().map(|a| a.and_then(|a| self.remember_variable(&*host, flow, a))).collect();
        let substitutor: Box<dyn ConeSubstitutor> = substitutor_by_map(SmallVec::from_vec(info.substitution.clone()), false);

        let process_effect = |a: &mut Self, host: &mut H, flow: &mut MutableFlow, condition: &super::contracts::BooleanExpression, operation: Option<Operation>| {
            let statements = {
                let mut approve = |s: OperationStatement| -> TypeStatements {
                    let mut r = LogicSystem::approve_operation_statement(flow, &s, operation.is_none());
                    // Only approve contract information for variables that were not reassigned in a lambda.
                    r.retain(|v, _| {
                        target_lambda.is_some()
                            || call_args_exit.is_none()
                            || !v.is_real()
                            || LogicSystem::is_same_value_in(call_args_exit.unwrap(), flow, v.as_real().unwrap())
                    });
                    r
                };
                approve_contract_statement(&*host, condition, &vars_for_conditional, Some(&*substitutor), true, &mut approve)
            };
            let Some(statements) = statements else { return }; // TODO upstream: the result is known to be false
            match operation {
                None => a.add_all_statements(host, flow, &statements),
                Some(op) => {
                    if let Some(v) = a.remember_variable(&*host, flow, call) {
                        a.add_all_conditionally(flow, OperationStatement { variable: v, operation: op }, &statements);
                    }
                }
            }
        };

        if vars_for_conditional.iter().any(|v| v.is_some()) {
            if target_lambda.is_none() {
                for (effect, condition) in &conditional_effects {
                    let EffectDeclaration::Returns(value) = &***effect else { continue };
                    process_effect(self, host, flow, condition, value.to_operation());
                }
            } else {
                for condition in &holds_in {
                    process_effect(self, host, flow, condition, None);
                }
            }
        }

        if target_lambda.is_none() {
            for (arguments_condition, returns_effect) in &conditional_returns {
                let EffectDeclaration::Returns(super::contracts::ConstantReference::NotNull) = &***returns_effect else { continue };
                let statements = {
                    let mut approve = |s: OperationStatement| LogicSystem::approve_operation_statement(flow, &s, true);
                    approve_contract_statement(&*host, arguments_condition, &all_vars, Some(&*substitutor), false, &mut approve)
                };
                for statement in statements.into_iter().flat_map(|s| s.into_values()) {
                    if LogicSystem::approve_type_statement(&*host, flow, &statement) {
                        let condition = OperationStatement { variable: DataFlowVariable::Synthetic(call), operation: Operation::NotEqNull };
                        let r = LogicSystem::approve_operation_statement(flow, &condition, true);
                        self.add_all_statements(host, flow, &r);
                    }
                }
            }
        }
    }

    /// `exitLiteralExpression` (body resolution skips literals that already have a resolved type).
    pub fn exit_literal_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_literal_expression(expr);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn enter_local_variable_declaration<H: DfaHost + ?Sized>(&mut self, host: &mut H, property: DeclKey) {
        let n = self.graph_builder.enter_variable_declaration(property);
        self.merge_incoming_flow(host, n, None);
    }

    /// `exitLocalVariableDeclaration`: `symbol` is the property's symbol, `initializer` its
    /// (resolved) initializer.
    pub fn exit_local_variable_declaration<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        property: DeclKey,
        symbol: ktrs_sema::symbols::CallableSymbol,
        initializer: Option<ExprRef>,
        had_explicit_type: bool,
    ) {
        let n = self.graph_builder.exit_variable_declaration(property);
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, _, flow| {
                // Create and remember local variable even if it isn't initialized yet.
                let variable = flow.remember_variable(&RealVariable::new(DfaSymbol::Callable(symbol), false, None, None, host.symbol_type(symbol)));
                let Some(initializer) = initializer else { return };
                a.exit_variable_initialization(host, flow, initializer, DfaSymbol::Callable(symbol), &variable, had_explicit_type, false);
            }),
        );
    }

    /// `exitVariableAssignment`: `property` is `calleeReference.toResolvedPropertySymbol()`.
    pub fn exit_variable_assignment<H: DfaHost + ?Sized>(&mut self, host: &mut H, assignment: ExprRef, lvalue: ExprRef, rvalue: ExprRef, property: Option<DfaSymbol>) {
        let info = property.map(|p| host.variable_decl_info(p));
        let (is_effectively_local, is_val) = match info {
            Some(VariableDeclInfo::Property(p)) => (p.is_effectively_local, !p.is_var),
            Some(VariableDeclInfo::BackingField { is_val } | VariableDeclInfo::Field { is_val }) => (false, is_val),
            Some(_) => (false, true),
            None => (false, false),
        };
        if is_effectively_local {
            if let Some(DfaSymbol::Callable(c)) = property {
                if let Some(d) = host.local_property_decl(c) {
                    let t = host.type_of(rvalue).refined_type_for_data_flow_or_self();
                    let node = host.source_node(assignment);
                    self.variable_assignment_analyzer.visit_assignment(host.hir_file(), node, d, t);
                }
            }
        }
        let n = self.graph_builder.exit_variable_assignment(assignment);
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, _, flow| {
                let Some(property) = property else { return };
                if is_effectively_local || is_val {
                    if let Some(DataFlowVariable::Real(v)) = a.remember_variable_without_unwrapping_alias(&*host, flow, lvalue) {
                        let index = a.new_assignment_index();
                        LogicSystem::record_new_assignment(flow, &v, index);
                        a.exit_variable_initialization(host, flow, rvalue, property, &v, false, true);
                    }
                } else if let Some(DataFlowVariable::Real(v)) = a.get_known_variable_without_unwrapping_alias(&*host, flow, lvalue) {
                    let index = a.new_assignment_index();
                    LogicSystem::record_new_assignment(flow, &v, index);
                }
                a.process_conditional_contract(host, flow, assignment, None, None);
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn exit_variable_initialization<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        flow: &mut MutableFlow,
        initializer: ExprRef,
        property: DfaSymbol,
        property_variable: &RealVariable,
        has_explicit_type: bool,
        is_assignment: bool,
    ) {
        let mut need_initializer_statement = is_assignment;
        let info = match host.variable_decl_info(property) {
            VariableDeclInfo::Property(p) => p,
            _ => PropertyInfo::default(),
        };
        let stability = property_variable.get_stability(flow, &*host);
        if stability == SmartcastStability::StableValue || stability == SmartcastStability::CapturedVariable {
            let initializer_variable = self.remember_variable_if_used_or_real(&*host, flow, initializer);
            match &initializer_variable {
                Some(DataFlowVariable::Real(iv)) if !has_explicit_type && self.compute_effective_stability(&*host, iv, flow, None) == SmartcastStability::StableValue => {
                    // val b = a; if (b != null) { /* a != null */ }
                    LogicSystem::add_local_variable_alias(flow, property_variable, iv);
                }
                Some(DataFlowVariable::Real(iv)) if info.is_implicit_when_subject => {
                    // `when (unstableProperty) { is A -> ... }`: report SMARTCAST_IMPOSSIBLE rather than UNRESOLVED_REFERENCE.
                    LogicSystem::add_one_way_alias(flow, property_variable, iv);
                    LogicSystem::copy_implications_for_one_way_alias(flow, property_variable, iv);
                }
                Some(iv) if !info.is_effectively_local || !info.is_var => {
                    // val b = x is String; val b = x?.foo(); val b = x?.foo (unstable real)
                    let translate_all = host.features().dfa_boolean_variables;
                    LogicSystem::translate_variable_from_condition_in_statements(flow, iv, &DataFlowVariable::Real(property_variable.clone()), &mut |i| {
                        (translate_all || matches!(i.condition.operation, Operation::EqNull | Operation::NotEqNull)).then_some(i)
                    });
                }
                _ => {
                    // Required for "reverse" implies - returns contracts (KT-79220).
                    need_initializer_statement = need_initializer_statement
                        || (matches!(host.shape(initializer), ExprShape::SmartCast { .. })
                            && flow.unwrap_real_variable(property_variable).original_type() != host.type_of(initializer));
                }
            }
        }
        if need_initializer_statement {
            let unwrapped = DataFlowVariable::Real(flow.unwrap_real_variable(property_variable));
            let s = type_eq(&unwrapped, host.type_of(initializer));
            self.add_type_statement(host, flow, &s);
        }
    }

    pub fn exit_throw_exception_node<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_throw_exception_node(expr);
        self.merge_incoming_flow(host, n, None);
    }

    // ----------------------------------- Boolean operators -----------------------------------

    pub fn enter_boolean_operator_expression<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef, is_and: bool) {
        let n = self.graph_builder.enter_boolean_operator_expression(expr, is_and);
        self.merge_incoming_flow(host, n, None);
    }

    /// `left_value` is `leftOperand.booleanLiteralValue`.
    pub fn exit_left_boolean_operator_expression_argument<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef, is_and: bool, left: ExprRef, left_value: Option<bool>) {
        let (left_exit, right_enter) = self.graph_builder.exit_left_boolean_operator_expression_argument(expr, is_and, left_value);
        self.merge_incoming_flow(host, left_exit, None);
        self.merge_incoming_flow(
            host,
            right_enter,
            Some(&mut |a, host, _, flow| {
                let Some(v) = a.get_known_variable_if_used(&*host, flow, left) else { return };
                let saturating = !is_and;
                a.commit_operation_statement(host, flow, &eq_bool(&v, !saturating));
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn exit_boolean_operator_expression<H: DfaHost + ?Sized>(
        &mut self,
        host: &mut H,
        expr: ExprRef,
        is_and: bool,
        left: ExprRef,
        right: ExprRef,
        left_value: Option<bool>,
        right_value: Option<bool>,
    ) {
        let n = self.graph_builder.exit_boolean_operator_expression(expr, is_and, left_value);
        let NodeKind::BooleanOperatorExit { left_operand_node, right_operand_node, .. } = *self.cfg().kind(n) else { unreachable!() };
        self.merge_incoming_flow(
            host,
            n,
            Some(&mut |a, host, path, flow| {
                let infer_more = host.features().infer_more_implications_from_boolean_expressions;
                // The saturating value is `true` for `||` and `false` for `&&`.
                let saturating = !is_and;
                let flow_from_left = a.get_flow(left_operand_node, path);
                let flow_from_right = a.get_flow(right_operand_node, path);
                let left_variable = if is_boolean(host.type_of(left)) { a.get_known_variable_if_used(&*host, &flow_from_left, left) } else { None };
                let right_variable = if is_boolean(host.type_of(right)) { a.get_known_variable_if_used(&*host, &flow_from_right, right) } else { None };
                let operator_variable = DataFlowVariable::Synthetic(expr);
                if !a.cfg().is_dead(n) && a.cfg().is_dead(right_operand_node) {
                    // If RHS cannot terminate, LHS has to be saturating.
                    if let Some(l) = &left_variable {
                        a.commit_operation_statement(host, flow, &eq_bool(l, saturating));
                    }
                } else if infer_more && left_value == Some(!saturating) {
                    // Value of the expression = value of the right hand side.
                    if let Some(r) = &right_variable {
                        LogicSystem::translate_variable_from_condition_in_statements(flow, r, &operator_variable, &mut Some);
                    }
                } else if infer_more && right_value == Some(!saturating) {
                    // Value of the expression = value of the left hand side.
                    if let Some(l) = &left_variable {
                        LogicSystem::translate_variable_from_condition_in_statements(flow, l, &operator_variable, &mut Some);
                    }
                } else {
                    let statements_from_right = a.get_type_statements_not_inherited_from(flow, &flow_from_right);
                    let when_right_is = |value: bool| -> TypeStatements {
                        match &right_variable {
                            Some(r) => LogicSystem::and_for_type_statements(
                                &statements_from_right,
                                &LogicSystem::approve_operation_statement_persistent(&flow_from_right, &eq_bool(r, value)),
                            ),
                            None => statements_from_right.clone(),
                        }
                    };
                    // If the result is not saturating, both sides executed and are not saturating.
                    let when_not_saturating = when_right_is(!saturating);
                    // If the result is saturating, either the left side is saturating, or both executed and the right is.
                    let when_saturating = match &left_variable {
                        Some(l) if right_variable.is_some() || infer_more => LogicSystem::or_for_type_statements(
                            &*host,
                            &LogicSystem::approve_operation_statement_persistent(&flow_from_left, &eq_bool(l, saturating)),
                            &if infer_more {
                                when_right_is(saturating)
                            } else {
                                LogicSystem::approve_operation_statement_persistent(&flow_from_right, &eq_bool(right_variable.as_ref().unwrap(), saturating))
                            },
                        ),
                        _ => TypeStatements::default(),
                    };
                    if infer_more {
                        // The entire boolean expression has to be true or false, so the `or` of the two is always correct.
                        let both = LogicSystem::or_for_type_statements(&*host, &when_saturating, &when_not_saturating);
                        a.add_all_statements(host, flow, &both);
                    }
                    a.add_all_conditionally(flow, eq_bool(&operator_variable, saturating), &when_saturating);
                    a.add_all_conditionally(flow, eq_bool(&operator_variable, !saturating), &when_not_saturating);
                }
            }),
        );
    }

    fn exit_boolean_not<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, call: ExprRef, argument: ExprRef) {
        let Some(argument_variable) = self.get_known_variable_if_used(&*host, flow, argument) else { return };
        let expression_variable = DataFlowVariable::Synthetic(call);
        LogicSystem::translate_variable_from_condition_in_statements(flow, &argument_variable, &expression_variable, &mut |i| match i.condition.operation {
            Operation::EqTrue => Some(implies(eq_bool(&expression_variable, false), i.effect)),
            Operation::EqFalse => Some(implies(eq_bool(&expression_variable, true), i.effect)),
            _ => None,
        });
    }

    // ----------------------------------- Annotations -----------------------------------

    pub fn enter_annotation<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.enter_fake_expression();
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_annotation<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        self.graph_builder.exit_fake_expression();
        self.reset_smart_cast_position(host);
    }

    pub fn enter_annotation_call<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.enter_fake_expression();
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_annotation_call<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        self.variable_assignment_analyzer.exit_function_call(true);
        let layer = self.graph_builder.exit_annotation_call(&*host);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        self.merge_incoming_flow(host, layer.value, None);
        self.graph_builder.exit_fake_expression();
        self.reset_smart_cast_position(host);
    }

    // ----------------------------------- Init block -----------------------------------

    pub fn enter_init_block<H: DfaHost + ?Sized>(&mut self, host: &mut H, init: DeclKey) {
        self.variable_assignment_analyzer.enter_anonymous_initializer(init);
        let n = self.graph_builder.enter_init_block(init);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_init_block<H: DfaHost + ?Sized>(&mut self, host: &mut H, init: DeclKey) -> GraphId {
        self.variable_assignment_analyzer.exit_anonymous_initializer(init);
        let (n, g) = self.graph_builder.exit_init_block(init);
        self.merge_incoming_flow(host, n, None);
        g
    }

    // ----------------------------------- Contract description -----------------------------------

    pub fn enter_contract_description<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let n = self.graph_builder.enter_fake_expression();
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_contract_description(&mut self) {
        self.graph_builder.exit_fake_expression();
    }

    // ----------------------------------- Elvis -----------------------------------

    pub fn enter_elvis(&mut self, elvis: ExprRef, lhs: ExprRef) {
        self.graph_builder.enter_elvis(elvis, lhs);
    }

    pub fn exit_elvis_lhs<H: DfaHost + ?Sized>(&mut self, host: &mut H, elvis: ExprRef, lhs: ExprRef) {
        let (lhs_exit, lhs_not_null, rhs_enter) = self.graph_builder.exit_elvis_lhs(&*host, elvis, lhs);
        self.merge_incoming_flow(host, lhs_exit, None);
        self.merge_incoming_flow(
            host,
            lhs_not_null,
            Some(&mut |a, host, _, flow| {
                let Some(v) = a.remember_variable_if_used_or_real(&*host, flow, lhs) else { return };
                a.commit_operation_statement(host, flow, &not_eq_null(&v));
            }),
        );
        self.merge_incoming_flow(
            host,
            rhs_enter,
            Some(&mut |a, host, _, flow| {
                let Some(v) = a.remember_variable_if_used_or_real(&*host, flow, lhs) else { return };
                a.commit_operation_statement(host, flow, &eq_null(&v));
            }),
        );
    }

    pub fn exit_elvis<H: DfaHost + ?Sized>(&mut self, host: &mut H, elvis: ExprRef, lhs: ExprRef, rhs: ExprRef, is_lhs_not_null: bool, call_completed: bool) {
        let layer = self.graph_builder.exit_elvis(&*host, is_lhs_not_null, call_completed);
        self.merge_lambda_exits(host, &layer.lambda_exit_nodes);
        let node = layer.value;
        self.merge_incoming_flow(
            host,
            node,
            Some(&mut |a, host, path, flow| {
                // If LHS is never null, the flow already contains all statements from LHS.
                if is_lhs_not_null {
                    return;
                }
                let elvis_variable = DataFlowVariable::Synthetic(elvis);
                // If (x ?: null) != null then x != null
                if host.resolved_type(rhs).is_some_and(tu::is_nullable_nothing) {
                    if let Some(l) = a.remember_variable_if_used_or_real(&*host, flow, lhs) {
                        LogicSystem::add_implication(flow, implies(not_eq_null(&elvis_variable), Statement::Operation(not_eq_null(&l))));
                    }
                }
                // If (null ?: x) != null then x != null
                if host.resolved_type(lhs).is_some_and(tu::is_nullable_nothing) {
                    if let Some(r) = a.remember_variable_if_used_or_real(&*host, flow, rhs) {
                        LogicSystem::add_implication(flow, implies(not_eq_null(&elvis_variable), Statement::Operation(not_eq_null(&r))));
                    }
                }
                // For any predicate P(x), if P(v) != P(u ?: v) then u != null.
                if let ExprShape::Literal(LiteralConst::Bool(rhs_value)) = host.shape(rhs) {
                    let first = a.cfg().node(node).previous_nodes[0];
                    let from = a.get_flow(first, path);
                    a.add_all_conditionally_from(host, flow, eq_bool(&elvis_variable, !rhs_value), &from);
                }
            }),
        );
    }

    // Callable reference

    pub fn exit_callable_reference<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_callable_reference(expr);
        self.merge_incoming_flow(host, n, None);
    }

    pub fn exit_get_class_call<H: DfaHost + ?Sized>(&mut self, host: &mut H, expr: ExprRef) {
        let n = self.graph_builder.exit_get_class_call(expr);
        self.merge_incoming_flow(host, n, None);
    }

    // ------------------------------------------------------ Utils ------------------------------------------------------

    fn merge_lambda_exits<H: DfaHost + ?Sized>(&mut self, host: &mut H, nodes: &[NodeId]) {
        for &n in nodes {
            self.merge_incoming_flow(host, n, None);
        }
    }

    /// `buildDefaultFlow`.
    fn build_default_flow<H: DfaHost + ?Sized>(&mut self, host: &mut H, node: NodeId, builder: &mut Option<Builder<'_, H>>) -> MutableFlow {
        let mut previous_flows = Vec::new();
        let mut statement_flows = Vec::new();
        for &p in &self.cfg().node(node).previous_nodes {
            let edge = self.cfg().edge_from(node, p);
            if !self.cfg().used_in_dfa(node, edge) {
                continue;
            }
            // For nodes that end alternate flows, use the alternate flow associated with the edge label.
            let flow = match self.cfg().kind(p) {
                NodeKind::FinallyBlockExit { try_expr, .. } => {
                    self.cfg().alternate_flow(p, FlowPath::CfgEdge(edge.label, *try_expr)).unwrap_or_else(|| self.cfg().flow(p)).clone()
                }
                _ => self.cfg().flow(p).clone(),
            };
            if edge.label != EdgeLabel::PostponedPath {
                statement_flows.push(flow.clone());
            }
            previous_flows.push(flow);
        }
        let mut result = LogicSystem::join_flow(&*host, &previous_flows, &statement_flows, self.cfg().is_union(node));
        if self.graph_builder.last_node_or_null() == Some(node) {
            let unchanged = previous_flows.len() == 1 && self.current_smart_cast_position.as_ref() == Some(&previous_flows[0]);
            if !unchanged {
                // Force-update the receiver stack as merging flows might have changed receivers' type statements.
                self.update_implicit_receivers(host, &result);
            }
            self.position_is_building = true;
        }
        if let Some(b) = builder {
            b(self, host, FlowPath::Default, &mut result);
        }
        result
    }

    /// `buildAlternateFlow`.
    fn build_alternate_flow<H: DfaHost + ?Sized>(&mut self, host: &mut H, node: NodeId, path: FlowPath, builder: &mut Option<Builder<'_, H>>) -> MutableFlow {
        let FlowPath::CfgEdge(label, path_fir) = path else { unreachable!() };
        let alternate_flow_start = matches!(self.cfg().kind(node), NodeKind::FinallyBlockEnter { .. });
        let node_fir = self.cfg().kind(node).try_expr();
        let mut previous_flows = Vec::new();
        let mut statement_flows = Vec::new();
        for &p in &self.cfg().node(node).previous_nodes {
            let edge = self.cfg().edge_from(node, p);
            if !self.cfg().used_in_dfa(node, edge) {
                continue;
            }
            // At nodes that start alternate flows only edges with matching labels are merged; when an
            // alternate flow is propagated through them (other `try`), only normal edges are.
            if alternate_flow_start {
                if Some(path_fir) == node_fir && edge.label != label {
                    continue;
                } else if Some(path_fir) != node_fir && edge.label != EdgeLabel::NormalPath {
                    continue;
                }
            }
            let flow = self.cfg().alternate_flow(p, path).unwrap_or_else(|| self.cfg().flow(p)).clone();
            if edge.label != EdgeLabel::PostponedPath {
                statement_flows.push(flow.clone());
            }
            previous_flows.push(flow);
        }
        let mut result = LogicSystem::join_flow(&*host, &previous_flows, &statement_flows, self.cfg().is_union(node));
        let was_building = std::mem::replace(&mut self.position_is_building, false);
        if let Some(b) = builder {
            b(self, host, path, &mut result);
        }
        self.position_is_building = was_building;
        result
    }

    /// `mergeIncomingFlow`.
    fn merge_incoming_flow<H: DfaHost + ?Sized>(&mut self, host: &mut H, node: NodeId, builder: Option<Builder<'_, H>>) {
        let mut builder = builder;
        let flow = self.build_default_flow(host, node, &mut builder);
        let frozen = flow.freeze();
        self.graph_builder.cfg.set_flow(node, frozen.clone());
        if self.position_is_building {
            self.position_is_building = false;
            self.current_smart_cast_position = Some(frozen);
        }
        self.propagate_alternate_flows(host, node, &mut builder);
    }

    fn propagate_alternate_flows<H: DfaHost + ?Sized>(&mut self, host: &mut H, node: NodeId, builder: &mut Option<Builder<'_, H>>) {
        let mut propagated: Vec<FlowPath> = Vec::new();
        let previous: Vec<NodeId> = self.cfg().node(node).previous_nodes.to_vec();
        for p in previous {
            let paths = self.cfg().alternate_flow_paths(p);
            if paths.is_empty() {
                continue;
            }
            let edge = self.cfg().edge_from(node, p);
            // Only propagate alternate flows which originate along a normal path edge and are used in DFA.
            if edge.label != EdgeLabel::NormalPath || !self.cfg().used_in_dfa(node, edge) {
                continue;
            }
            for path in paths {
                // If the source node ends alternate flows, do not propagate the ones which have ended.
                let FlowPath::CfgEdge(_, fir) = path else { continue };
                if !self.graph_builder.within_finally_block(fir) {
                    continue;
                }
                if !propagated.contains(&path) {
                    propagated.push(path);
                    let f = self.build_alternate_flow(host, node, path, builder).freeze();
                    self.graph_builder.cfg.add_alternate_flow(node, path, f);
                }
            }
        }
    }

    fn create_alternate_flows<H: DfaHost + ?Sized>(&mut self, host: &mut H, node: NodeId) {
        let mut created: Vec<EdgeLabel> = Vec::new();
        let try_expr = self.cfg().kind(node).try_expr().expect("finally enter node");
        let previous: Vec<NodeId> = self.cfg().node(node).previous_nodes.to_vec();
        for p in previous {
            let edge = self.cfg().edge_from(node, p);
            if edge.label == EdgeLabel::UncaughtExceptionPath || !self.cfg().used_in_dfa(node, edge) {
                continue;
            }
            if !created.contains(&edge.label) {
                created.push(edge.label);
                let path = FlowPath::CfgEdge(edge.label, try_expr);
                let f = self.build_alternate_flow(host, node, path, &mut None).freeze();
                self.graph_builder.cfg.add_alternate_flow(node, path, f);
            }
        }
    }

    fn get_flow(&self, node: NodeId, path: FlowPath) -> PersistentFlow {
        match path {
            FlowPath::Default => self.cfg().flow(node).clone(),
            _ => self.cfg().alternate_flow(node, path).unwrap_or_else(|| panic!("no alternate flow for {:?}", path)).clone(),
        }
    }

    /// `resetSmartCastPosition`: roll back to the state of the last node.
    pub fn reset_smart_cast_position<H: DfaHost + ?Sized>(&mut self, host: &mut H) {
        let flow = self.graph_builder.last_node_or_null().filter(|n| self.cfg().flow_initialized(*n)).map(|n| self.cfg().flow(n).clone());
        self.reset_smart_cast_position_to(host, flow);
    }

    fn reset_smart_cast_position_to<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: Option<PersistentFlow>) {
        if self.current_smart_cast_position == flow {
            return;
        }
        let previous = self.current_smart_cast_position.take();
        for (symbol, original_type) in host.implicit_values() {
            let variable = DataFlowVariable::Real(RealVariable::implicit(symbol, original_type));
            let new = flow.as_ref().and_then(|f| f.get_type_statement(&variable));
            if new != previous.as_ref().and_then(|f| f.get_type_statement(&variable)) {
                let s = new.unwrap_or_else(|| TypeStatement::new(variable.clone()));
                let ty = s.smart_casted_type(host.type_context(), original_type);
                host.implicit_updated(symbol, ty);
            }
        }
        self.current_smart_cast_position = flow;
    }

    /// The receiver part of `resetSmartCastPositionTo(result)` for a flow being built.
    fn update_implicit_receivers<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &Flow) {
        let previous = self.current_smart_cast_position.take();
        for (symbol, original_type) in host.implicit_values() {
            let variable = DataFlowVariable::Real(RealVariable::implicit(symbol, original_type));
            let new = flow.get_type_statement(&variable);
            if new != previous.as_ref().and_then(|f| f.get_type_statement(&variable)) {
                let s = new.unwrap_or_else(|| TypeStatement::new(variable.clone()));
                let ty = s.smart_casted_type(host.type_context(), original_type);
                host.implicit_updated(symbol, ty);
            }
        }
        self.current_smart_cast_position = previous;
    }

    fn is_same_value_in<H: DfaHost + ?Sized>(&self, host: &H, other: &Flow, fir: ExprRef, original: &Flow) -> bool {
        match self.get_known_variable_without_unwrapping_alias(host, other, fir) {
            Some(DataFlowVariable::Real(v)) => LogicSystem::is_same_value_in(other, original, &v),
            _ => true,
        }
    }

    fn add_type_statement<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, info: &TypeStatement) {
        let Some(new) = LogicSystem::add_type_statement(flow, info) else { return };
        if let DataFlowVariable::Real(r) = &new.variable {
            if r.is_implicit() && self.position_is_building {
                let ty = new.smart_casted_type(host.type_context(), r.original_type());
                host.implicit_updated(r.symbol(), ty);
            }
        }
    }

    fn add_all_statements<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, statements: &TypeStatements) {
        for s in statements.values() {
            self.add_type_statement(host, flow, s);
        }
    }

    fn add_all_conditionally(&mut self, flow: &mut MutableFlow, condition: OperationStatement, statements: &TypeStatements) {
        for s in statements.values() {
            LogicSystem::add_implication(flow, implies(condition.clone(), Statement::Type(s.clone())));
        }
    }

    fn add_all_conditionally_from<H: DfaHost + ?Sized>(&mut self, _host: &mut H, flow: &mut MutableFlow, condition: OperationStatement, from: &Flow) {
        let statements = self.get_type_statements_not_inherited_from(flow, from);
        self.add_all_conditionally(flow, condition, &statements);
    }

    /// `getTypeStatementsNotInheritedFrom`.
    fn get_type_statements_not_inherited_from(&self, flow: &Flow, parent: &Flow) -> TypeStatements {
        // Upstream visits all of `parent.knownVariables`; statements can only differ for variables
        // whose statement or alias differs between the two flows (shared subtrees are skipped).
        let mut candidates: Vec<DataFlowVariable> = Vec::new();
        parent.approved_type_statements.for_each_diff(&flow.approved_type_statements, &mut |v| candidates.push(v.clone()));
        parent.direct_alias_map.for_each_diff(&flow.direct_alias_map, &mut |v| candidates.push(DataFlowVariable::Real(v.clone())));
        let mut out = TypeStatements::default();
        for v in candidates {
            let known = parent.approved_type_statements.contains_key(&v) || v.as_real().is_some_and(|r| parent.direct_alias_map.contains_key(r));
            if !known || out.contains_key(&v) {
                continue;
            }
            if flow.unwrap_variable(&v) != v {
                continue; // will add a statement for the aliased variable instead
            }
            if let Some(s) = parent.get_type_statement(&v) {
                if Some(&s) != flow.get_type_statement(&v).as_ref() {
                    out.insert(v, s);
                }
            }
        }
        out
    }

    fn commit_operation_statement<H: DfaHost + ?Sized>(&mut self, host: &mut H, flow: &mut MutableFlow, statement: &OperationStatement) {
        let statements = LogicSystem::approve_operation_statement(flow, statement, true);
        self.add_all_statements(host, flow, &statements);
    }

    /// `Flow.getKnownVariableWithoutUnwrappingAlias`.
    pub fn get_known_variable_without_unwrapping_alias<H: DfaHost + ?Sized>(&self, host: &H, flow: &Flow, fir: ExprRef) -> Option<DataFlowVariable> {
        flow.get_variable_if_known(host, fir, &mut |f, v, in_receivers| if in_receivers { self.unwrap_variable_if_stable(host, f, v) } else { Some(v) })
    }

    fn remember_variable_without_unwrapping_alias<H: DfaHost + ?Sized>(&self, host: &H, flow: &mut MutableFlow, fir: ExprRef) -> Option<DataFlowVariable> {
        flow.remember(host, fir, &mut |f, v, in_receivers| if in_receivers { self.unwrap_variable_if_stable(host, f, v) } else { Some(v) })
    }

    /// `getKnownVariableIfUsed`: for non-type statements (`variable eq true`).
    fn get_known_variable_if_used<H: DfaHost + ?Sized>(&self, host: &H, flow: &Flow, fir: ExprRef) -> Option<DataFlowVariable> {
        let v = flow.get_variable_if_known(host, fir, &mut |f, v, _| self.unwrap_variable_if_stable(host, f, v))?;
        flow.get_implications(&v).is_some_and(|i| !i.is_empty()).then_some(v)
    }

    /// `rememberVariableIfUsedOrReal`: for type statements.
    fn remember_variable_if_used_or_real<H: DfaHost + ?Sized>(&self, host: &H, flow: &mut MutableFlow, fir: ExprRef) -> Option<DataFlowVariable> {
        let v = self.remember_variable(host, flow, fir)?;
        (v.is_real() || flow.get_implications(&v).is_some_and(|i| !i.is_empty())).then_some(v)
    }

    /// `rememberVariable`: `None` only if the variable is an unstable alias.
    fn remember_variable<H: DfaHost + ?Sized>(&self, host: &H, flow: &mut MutableFlow, fir: ExprRef) -> Option<DataFlowVariable> {
        flow.remember(host, fir, &mut |f, v, _| self.unwrap_variable_if_stable(host, f, v))
    }

    /// `Flow.unwrapVariableIfStable`.
    fn unwrap_variable_if_stable<H: DfaHost + ?Sized>(&self, host: &H, flow: &Flow, variable: RealVariable) -> Option<RealVariable> {
        let unwrapped = flow.unwrap_real_variable(&variable);
        if unwrapped != variable {
            return if self.is_unstable_local_variable(host, &variable, None) { None } else { Some(unwrapped) };
        }
        Some(unwrapped)
    }

    /// `MutableFlow.getLocal(symbol, create)` for a local property declaration.
    fn get_local<H: DfaHost + ?Sized>(&self, host: &H, flow: &mut MutableFlow, property: DeclKey, create: bool) -> Option<RealVariable> {
        let symbol = host.local_property_symbol(property)?;
        let prototype = RealVariable::new(DfaSymbol::Callable(symbol), false, None, None, host.symbol_type(symbol));
        if create {
            Some(flow.remember_variable(&prototype))
        } else {
            flow.get_real_variable_if_known(&prototype)
        }
    }
}

fn push_unique(v: &mut Vec<TypeStatement>, s: TypeStatement) {
    if !v.contains(&s) {
        v.push(s);
    }
}
