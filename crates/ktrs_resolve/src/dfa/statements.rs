//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/statements.kt,
//! model.kt, util.kt and compiler/fir/tree/src/org/jetbrains/kotlin/fir/DfaType.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! `PersistentTypeStatement`/`MutableTypeStatement` are one type: both keep insertion-ordered
//! sets (`linkedSetOf`/`persistentSetOf`), and `PVec` gives the persistence.

use std::fmt;

use indexmap::IndexMap;
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{TypeId, TypeKind};

use super::host::DfaSymbol;
use super::pmap::PVec;
use super::variables::{DataFlowVariable, RealVariable};

/// `DfaType`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum DfaType {
    Cone(TypeId),
    Symbol(DfaSymbol),
    BooleanLiteral(bool),
}

impl fmt::Debug for DfaType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DfaType::Cone(t) => write!(f, "{:?}", t),
            DfaType::Symbol(s) => write!(f, "{:?}", s),
            DfaType::BooleanLiteral(b) => write!(f, "{}", b),
        }
    }
}

/// `Operation`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Operation {
    EqTrue,
    EqFalse,
    EqNull,
    NotEqNull,
    IsNullableNonError,
}

impl Operation {
    /// `valueIfKnown(given)`.
    pub fn value_if_known(self, given: Operation) -> Option<bool> {
        use Operation::*;
        match self {
            EqTrue | EqFalse => {
                if given == NotEqNull || given == IsNullableNonError {
                    None
                } else {
                    Some(given == self)
                }
            }
            EqNull => {
                if given == IsNullableNonError {
                    None
                } else {
                    Some(given == EqNull)
                }
            }
            NotEqNull => {
                if given == IsNullableNonError {
                    None
                } else {
                    Some(given != EqNull)
                }
            }
            IsNullableNonError => {
                if given == NotEqNull {
                    None
                } else {
                    Some(true)
                }
            }
        }
    }
    pub fn render(self) -> &'static str {
        match self {
            Operation::EqTrue => "== True",
            Operation::EqFalse => "== False",
            Operation::EqNull => "== Null",
            Operation::NotEqNull => "!= Null",
            Operation::IsNullableNonError => "is NonError?",
        }
    }
}

/// `OperationStatement`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OperationStatement {
    pub variable: DataFlowVariable,
    pub operation: Operation,
}

impl fmt::Debug for OperationStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {}", self.variable, self.operation.render())
    }
}

/// `TypeStatement` (`PersistentTypeStatement` and `MutableTypeStatement`).
#[derive(Clone, PartialEq, Eq)]
pub struct TypeStatement {
    pub variable: DataFlowVariable,
    pub upper_types: PVec<TypeId>,
    pub lower_types: PVec<DfaType>,
}

impl TypeStatement {
    pub fn new(variable: DataFlowVariable) -> TypeStatement {
        TypeStatement { variable, upper_types: PVec::default(), lower_types: PVec::default() }
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.upper_types.is_empty() && self.lower_types.is_empty()
    }
    #[inline]
    pub fn is_not_empty(&self) -> bool {
        !self.is_empty()
    }
    /// `copy(variable = ...)`.
    pub fn with_variable(&self, variable: DataFlowVariable) -> TypeStatement {
        TypeStatement { variable, upper_types: self.upper_types.clone(), lower_types: self.lower_types.clone() }
    }
    /// `this += other` (`MutableTypeStatement.plusAssign`).
    pub fn add_all(&mut self, other: &TypeStatement) {
        self.upper_types = self.upper_types.set_adding_all(other.upper_types.iter());
        self.lower_types = self.lower_types.set_adding_all(other.lower_types.iter());
    }
    /// `renderType()`.
    pub fn render_type(&self) -> String {
        let mut parts = Vec::new();
        if !self.upper_types.is_empty() {
            parts.push(self.upper_types.iter().map(|t| format!("{:?}", t)).collect::<Vec<_>>().join(" & "));
        }
        if !self.lower_types.is_empty() {
            parts.push(format!("¬({})", self.lower_types.iter().map(|t| format!("{:?}", t)).collect::<Vec<_>>().join(" | ")));
        }
        parts.join(" & ")
    }
    /// `TypeStatement.smartCastedType(context)`.
    pub fn smart_casted_type(&self, ctx: TypeContext<'_>, original_type: TypeId) -> TypeId {
        if self.upper_types.is_empty() {
            original_type
        } else {
            let mut types: Vec<TypeId> = self.upper_types.to_vec();
            types.push(original_type);
            ctx.intersect_types(&types)
        }
    }
}

impl fmt::Debug for TypeStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.variable, self.render_type())
    }
}

/// `Statement`.
#[derive(Clone, PartialEq, Eq)]
pub enum Statement {
    Operation(OperationStatement),
    Type(TypeStatement),
}

impl Statement {
    pub fn variable(&self) -> &DataFlowVariable {
        match self {
            Statement::Operation(o) => &o.variable,
            Statement::Type(t) => &t.variable,
        }
    }
    /// `Statement.replaceVariable(from, to)`.
    pub fn replace_variable(&self, from: &RealVariable, to: &RealVariable) -> Statement {
        if self.variable().as_real() != Some(from) {
            return self.clone();
        }
        let to = DataFlowVariable::Real(to.clone());
        match self {
            Statement::Operation(o) => Statement::Operation(OperationStatement { variable: to, operation: o.operation }),
            Statement::Type(t) => Statement::Type(t.with_variable(to)),
        }
    }
}

impl fmt::Debug for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Statement::Operation(o) => o.fmt(f),
            Statement::Type(t) => t.fmt(f),
        }
    }
}

/// `Implication`.
#[derive(Clone, PartialEq, Eq)]
pub struct Implication {
    pub condition: OperationStatement,
    pub effect: Statement,
}

impl fmt::Debug for Implication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} -> {:?}", self.condition, self.effect)
    }
}

/// `TypeStatements` (`Map<DataFlowVariable, TypeStatement>`; built with insertion order).
pub type TypeStatements = IndexMap<DataFlowVariable, TypeStatement, rustc_hash::FxBuildHasher>;

// --------------------------------------------------------------------------- DSL (model.kt)

/// `variable eq constant` (Boolean).
pub fn eq_bool(v: &DataFlowVariable, constant: bool) -> OperationStatement {
    OperationStatement { variable: v.clone(), operation: if constant { Operation::EqTrue } else { Operation::EqFalse } }
}
/// `variable eq null`.
pub fn eq_null(v: &DataFlowVariable) -> OperationStatement {
    OperationStatement { variable: v.clone(), operation: Operation::EqNull }
}
/// `variable notEq null`.
pub fn not_eq_null(v: &DataFlowVariable) -> OperationStatement {
    OperationStatement { variable: v.clone(), operation: Operation::NotEqNull }
}
/// `isNullableNonError()`.
pub fn is_nullable_non_error(v: &DataFlowVariable) -> OperationStatement {
    OperationStatement { variable: v.clone(), operation: Operation::IsNullableNonError }
}
/// `condition implies effect`.
pub fn implies(condition: OperationStatement, effect: Statement) -> Implication {
    Implication { condition, effect }
}

/// `RealVariable valueNotEq symbols`.
pub fn value_not_eq_symbols(v: &RealVariable, symbols: &[DfaSymbol]) -> TypeStatement {
    let mut lower = Vec::new();
    for s in symbols {
        let t = DfaType::Symbol(*s);
        if !lower.contains(&t) {
            lower.push(t);
        }
    }
    TypeStatement { variable: DataFlowVariable::Real(v.clone()), upper_types: PVec::default(), lower_types: PVec::from_vec(lower) }
}
/// `RealVariable valueNotEq boolean`.
pub fn value_not_eq_bool(v: &RealVariable, b: bool) -> TypeStatement {
    TypeStatement {
        variable: DataFlowVariable::Real(v.clone()),
        upper_types: PVec::default(),
        lower_types: PVec::from_vec(vec![DfaType::BooleanLiteral(b)]),
    }
}
/// `variable typeEq type`: the statement holds `type.refinedTypeForDataFlowOrSelf`.
pub fn type_eq(v: &DataFlowVariable, t: TypeId) -> TypeStatement {
    let upper = if matches!(t.kind(), TypeKind::Error { .. }) { Vec::new() } else { vec![t.refined_type_for_data_flow_or_self()] };
    TypeStatement { variable: v.clone(), upper_types: PVec::from_vec(upper), lower_types: PVec::default() }
}
/// `variable typeNotEq type`.
pub fn type_not_eq(v: &DataFlowVariable, t: TypeId) -> TypeStatement {
    let lower = if matches!(t.kind(), TypeKind::Error { .. }) { Vec::new() } else { vec![DfaType::Cone(t)] };
    TypeStatement { variable: v.clone(), upper_types: PVec::default(), lower_types: PVec::from_vec(lower) }
}
