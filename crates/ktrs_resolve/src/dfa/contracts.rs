//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/contracts.kt, the
//! contract description model of core/compiler.common .../contracts/description (`KtEffectDeclaration`
//! and friends, specialized to cone types as in compiler/fir/tree .../contracts/description/ConeValues.kt)
//! and core/compiler.common/src/org/jetbrains/kotlin/contracts/description/EventOccurrencesRange.kt,
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Only the resolved form (`FirResolvedContractDescription.effects`) is modeled; contract
//! resolution from source (`ConeEffectExtractor`) and from metadata produce it.

use ktrs_sema::typesystem::substitution::ConeSubstitutor;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::TypeId;

use super::host::DfaHost;
use super::logic_system::LogicSystem;
use super::statements::{type_eq, type_not_eq, Operation, OperationStatement, TypeStatements};
use super::variables::DataFlowVariable;

/// `EventOccurrencesRange`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EventOccurrencesRange {
    Zero,
    AtMostOnce,
    ExactlyOnce,
    AtLeastOnce,
    MoreThanOnce,
    Unknown,
}

impl EventOccurrencesRange {
    fn bounds(self) -> (u8, u8) {
        match self {
            EventOccurrencesRange::Zero => (0, 0),
            EventOccurrencesRange::AtMostOnce => (0, 1),
            EventOccurrencesRange::ExactlyOnce => (1, 1),
            EventOccurrencesRange::AtLeastOnce => (1, 3),
            EventOccurrencesRange::MoreThanOnce => (2, 3),
            EventOccurrencesRange::Unknown => (0, 3),
        }
    }
    fn from_range(left: u8, right: u8) -> EventOccurrencesRange {
        match (left.min(2), right.min(3)) {
            (0, 0) => EventOccurrencesRange::Zero,
            (0, 1) => EventOccurrencesRange::AtMostOnce,
            (0, 2) | (0, 3) => EventOccurrencesRange::Unknown,
            (1, 1) => EventOccurrencesRange::ExactlyOnce,
            (1, 2) | (1, 3) => EventOccurrencesRange::AtLeastOnce,
            (2, 2) | (2, 3) | (3, 3) => EventOccurrencesRange::MoreThanOnce,
            _ => panic!("invalid occurrences range"),
        }
    }
    pub fn or(self, other: EventOccurrencesRange) -> EventOccurrencesRange {
        let (a, b) = (self.bounds(), other.bounds());
        Self::from_range(a.0.min(b.0), a.1.max(b.1))
    }
    pub fn plus(self, other: EventOccurrencesRange) -> EventOccurrencesRange {
        let (a, b) = (self.bounds(), other.bounds());
        Self::from_range(a.0 + b.0, a.1 + b.1)
    }
    pub fn contains(self, other: EventOccurrencesRange) -> bool {
        let (a, b) = (self.bounds(), other.bounds());
        a.0 <= b.0 && b.1 <= a.1
    }
    pub fn is_definitely_visited(self) -> bool {
        matches!(self, EventOccurrencesRange::ExactlyOnce | EventOccurrencesRange::AtLeastOnce | EventOccurrencesRange::MoreThanOnce)
    }
    pub fn can_be_visited(self) -> bool {
        self != EventOccurrencesRange::Zero
    }
    pub fn can_be_revisited(self) -> bool {
        matches!(self, EventOccurrencesRange::Unknown | EventOccurrencesRange::AtLeastOnce | EventOccurrencesRange::MoreThanOnce)
    }
}

/// `EventOccurrencesRange?.isInPlace`.
pub fn is_in_place(kind: Option<EventOccurrencesRange>) -> bool {
    kind.is_some()
}

/// `ConeConstantReference` (`ConeContractConstantValues`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConstantReference {
    Null,
    Wildcard,
    NotNull,
    True,
    False,
}

impl ConstantReference {
    /// `ConeConstantReference.toOperation()`.
    pub fn to_operation(self) -> Option<Operation> {
        match self {
            ConstantReference::Wildcard => None,
            ConstantReference::Null => Some(Operation::EqNull),
            ConstantReference::NotNull => Some(Operation::NotEqNull),
            ConstantReference::True => Some(Operation::EqTrue),
            ConstantReference::False => Some(Operation::EqFalse),
        }
    }
}

/// `LogicOperationKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LogicOperationKind {
    And,
    Or,
}

/// `ConeBooleanExpression`. Parameter indices are `parameterIndex` (`-1` = receiver).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum BooleanExpression {
    /// `ConeBooleanConstantReference` (`TRUE`/`FALSE`).
    Constant(bool),
    /// `ConeLogicalNot`.
    Not(Box<BooleanExpression>),
    /// `ConeIsInstancePredicate`.
    IsInstance { parameter_index: i32, ty: TypeId, is_negated: bool },
    /// `ConeIsNullPredicate`.
    IsNull { parameter_index: i32, is_negated: bool },
    /// `ConeBooleanValueParameterReference`.
    BooleanParameter { parameter_index: i32 },
    /// `ConeBinaryLogicExpression`.
    Binary { left: Box<BooleanExpression>, right: Box<BooleanExpression>, kind: LogicOperationKind },
    /// Any other element (error elements, ...): approves nothing.
    Other,
}

/// `ConeEffectDeclaration`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum EffectDeclaration {
    /// `ConeReturnsEffectDeclaration`.
    Returns(ConstantReference),
    /// `ConeCallsEffectDeclaration`.
    CallsInPlace { parameter_index: i32, kind: EventOccurrencesRange },
    /// `ConeConditionalEffectDeclaration`: `effect -> condition`.
    Conditional { effect: Box<EffectDeclaration>, condition: BooleanExpression },
    /// `ConeConditionalReturnsDeclaration`: `argumentsCondition -> returnsEffect`.
    ConditionalReturns { arguments_condition: BooleanExpression, returns_effect: Box<EffectDeclaration> },
    /// `ConeHoldsInEffectDeclaration`.
    HoldsIn { arguments_condition: BooleanExpression, parameter_index: i32 },
    /// `ConeReturnsResultOfDeclaration` / `ConeReturnsParameterDeclaration` (not used by DFA).
    Other,
}

/// `FirResolvedContractDescription`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct ResolvedContract {
    pub effects: Vec<EffectDeclaration>,
}

/// `LogicSystem.approveContractStatement`: `None` if the statement is always false.
///
/// `arguments[0]` is the receiver (`None` if absent).
pub fn approve_contract_statement<H: DfaHost + ?Sized>(
    host: &H,
    statement: &BooleanExpression,
    arguments: &[Option<DataFlowVariable>],
    substitutor: Option<&dyn ConeSubstitutor>,
    types_only_from_real_vars: bool,
    approve_operation_statement: &mut dyn FnMut(OperationStatement) -> TypeStatements,
) -> Option<TypeStatements> {
    visit(host, statement, false, arguments, substitutor, types_only_from_real_vars, approve_operation_statement)
}

fn process_eq_null(v: &DataFlowVariable, is_eq: bool, approve: &mut dyn FnMut(OperationStatement) -> TypeStatements) -> TypeStatements {
    approve(OperationStatement { variable: v.clone(), operation: if is_eq { Operation::EqNull } else { Operation::NotEqNull } })
}

fn argument(arguments: &[Option<DataFlowVariable>], parameter_index: i32) -> Option<&DataFlowVariable> {
    let i = parameter_index + 1;
    if i < 0 {
        return None;
    }
    arguments.get(i as usize)?.as_ref()
}

fn visit<H: DfaHost + ?Sized>(
    host: &H,
    e: &BooleanExpression,
    inverted: bool,
    arguments: &[Option<DataFlowVariable>],
    substitutor: Option<&dyn ConeSubstitutor>,
    types_only_from_real_vars: bool,
    approve: &mut dyn FnMut(OperationStatement) -> TypeStatements,
) -> Option<TypeStatements> {
    let ctx = host.type_context();
    match e {
        BooleanExpression::Constant(value) => {
            if inverted == *value {
                None
            } else {
                Some(TypeStatements::default())
            }
        }
        BooleanExpression::Not(arg) => visit(host, arg, !inverted, arguments, substitutor, types_only_from_real_vars, approve),
        BooleanExpression::IsInstance { parameter_index, ty, is_negated } => {
            let Some(it) = argument(arguments, *parameter_index) else { return Some(TypeStatements::default()) };
            let is_type = inverted == *is_negated;
            let substituted = substitutor.and_then(|s| s.substitute_or_null(ctx, *ty)).unwrap_or(*ty);
            if tu::is_any(substituted) {
                Some(process_eq_null(it, !is_type, approve))
            } else if tu::is_nullable_nothing(substituted) {
                Some(process_eq_null(it, is_type, approve))
            } else {
                // x is (T & Any) || x !is T? => x != null
                let from_nullability = if (is_type && !ctx.can_be_null(*ty, false)) || (!is_type && tu::is_marked_nullable(*ty)) {
                    process_eq_null(it, false, approve)
                } else {
                    TypeStatements::default()
                };
                let from_type = if types_only_from_real_vars && !it.is_real() {
                    from_nullability.clone()
                } else {
                    let s = if is_type { type_eq(it, substituted) } else { type_not_eq(it, substituted) };
                    let mut m = TypeStatements::default();
                    m.insert(it.clone(), s);
                    m
                };
                Some(LogicSystem::and_for_type_statements(&from_nullability, &from_type))
            }
        }
        BooleanExpression::IsNull { parameter_index, is_negated } => Some(match argument(arguments, *parameter_index) {
            Some(it) => process_eq_null(it, inverted == *is_negated, approve),
            None => TypeStatements::default(),
        }),
        BooleanExpression::BooleanParameter { parameter_index } => Some(match argument(arguments, *parameter_index) {
            Some(it) => approve(OperationStatement { variable: it.clone(), operation: if !inverted { Operation::EqTrue } else { Operation::EqFalse } }),
            None => TypeStatements::default(),
        }),
        BooleanExpression::Binary { left, right, kind } => {
            let a = visit(host, left, inverted, arguments, substitutor, types_only_from_real_vars, approve);
            let b = visit(host, right, inverted, arguments, substitutor, types_only_from_real_vars, approve);
            let is_and = inverted != (*kind == LogicOperationKind::And);
            match (a, b) {
                (None, b) => b.filter(|_| !is_and),
                (a, None) => a.filter(|_| !is_and),
                (Some(a), Some(b)) => Some(if is_and {
                    LogicSystem::and_for_type_statements(&a, &b)
                } else {
                    LogicSystem::or_for_type_statements(host, &a, &b)
                }),
            }
        }
        BooleanExpression::Other => Some(TypeStatements::default()),
    }
}
