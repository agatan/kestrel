//! Port of compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/deserialization/
//! FirContractDeserializer.kt and core/deserialization.common/src/org/jetbrains/kotlin/
//! serialization/deserialization/ProtoBufContractDeserializer.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust; effects are produced directly in the resolved
//! form used by data flow analysis (`ResolvedContract`).
//!
//! Effects that cannot be loaded (unknown expression shapes, references to missing parameters)
//! are dropped, exactly as upstream (`loadPossiblyConditionalEffect` returns `null`).

use ktrs_jvm::metadata::flags::ExpressionFlags;
use ktrs_jvm::metadata::proto::{
    self, EffectConditionKind, EffectType, ExpressionConstantValue, InvocationKind,
};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::Signature;
use ktrs_sema::types::{TypeId, TypeKind};

use crate::dfa::contracts::{
    BooleanExpression, ConstantReference, EffectDeclaration, EventOccurrencesRange,
    LogicOperationKind, ResolvedContract,
};

use super::context::{Context, DResult};

/// The parameters an effect may reference (`extractVariable`): the receiver of the owning
/// callable (the property for accessors), the owner function's value parameters, then the
/// owning callable's context parameters.
pub(crate) struct ContractOwner {
    /// `ownerCallable.receiverParameter?.typeRef`.
    pub(crate) receiver: Option<TypeId>,
    /// `ownerFunction.valueParameters` types.
    pub(crate) value_parameters: Vec<TypeId>,
    /// `ownerCallable.contextParameters` types.
    pub(crate) context_parameters: Vec<TypeId>,
}

impl ContractOwner {
    /// `owner` is the callable (the property for accessors); `function` the function whose
    /// value parameters are referenced (the accessor), `None` when it is `owner`.
    pub(crate) fn of(signature: &Signature, value_parameters_of: Option<&Signature>) -> ContractOwner {
        let vp = value_parameters_of.unwrap_or(signature);
        ContractOwner {
            receiver: signature.receiver,
            value_parameters: vp.value_parameters.iter().map(|p| p.ty).collect(),
            context_parameters: signature.context_parameters.iter().map(|p| p.ty).collect(),
        }
    }
}

/// A value parameter reference (`KtValueParameterReference` / `KtBooleanValueParameterReference`).
#[derive(Clone, Copy)]
struct ParameterReference {
    index: i32,
    is_boolean: bool,
}

/// `typeRef.isBoolean` (unexpanded, not nullable).
fn is_boolean(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, nullable: false, .. } if *class == standard_class_ids().boolean)
}

impl Context<'_> {
    /// `FirContractDeserializer.loadContract`: `None` when no effect could be loaded.
    pub(crate) fn load_contract(&self, p: &proto::Contract, owner: &ContractOwner) -> DResult<Option<ResolvedContract>> {
        let mut effects = Vec::new();
        for e in &p.effect {
            if let Some(effect) = self.load_possibly_conditional_effect(e, owner)? {
                effects.push(effect);
            }
        }
        Ok((!effects.is_empty()).then_some(ResolvedContract { effects }))
    }

    fn load_possibly_conditional_effect(&self, p: &proto::Effect, owner: &ContractOwner) -> DResult<Option<EffectDeclaration>> {
        if let Some(conclusion) = &p.conclusion_of_conditional_effect {
            let Some(condition) = self.load_expression(conclusion, owner)? else { return Ok(None) };
            return Ok(match p.condition_kind() {
                EffectConditionKind::ConclusionCondition => self
                    .load_simple_effect(p, owner)?
                    .map(|effect| EffectDeclaration::Conditional { effect: Box::new(effect), condition }),
                EffectConditionKind::ReturnsCondition => self
                    .load_simple_effect(p, owner)?
                    .map(|effect| EffectDeclaration::ConditionalReturns { arguments_condition: condition, returns_effect: Box::new(effect) }),
                EffectConditionKind::HoldsinCondition => {
                    let Some(argument) = p.effect_constructor_argument.first() else { return Ok(None) };
                    self.extract_variable_of(argument, owner)
                        .map(|r| EffectDeclaration::HoldsIn { arguments_condition: condition, parameter_index: r.index })
                }
            });
        }
        self.load_simple_effect(p, owner)
    }

    fn load_simple_effect(&self, p: &proto::Effect, owner: &ContractOwner) -> DResult<Option<EffectDeclaration>> {
        let Some(effect_type) = p.effect_type else { return Ok(None) };
        let first = p.effect_constructor_argument.first();
        Ok(match effect_type {
            EffectType::ReturnsConstant => {
                let value = match first {
                    None => ConstantReference::Wildcard,
                    // `loadExpression(argument) as? KtConstantReference`: only boolean constants
                    // survive `extractPrimitiveExpression`, `null` constants are dropped.
                    Some(argument) => match self.load_expression(argument, owner)? {
                        Some(BooleanExpression::Constant(true)) => ConstantReference::True,
                        Some(BooleanExpression::Constant(false)) => ConstantReference::False,
                        _ => return Ok(None),
                    },
                };
                Some(EffectDeclaration::Returns(value))
            }
            EffectType::ReturnsNotNull => Some(EffectDeclaration::Returns(ConstantReference::NotNull)),
            EffectType::Calls => {
                let Some(argument) = first else { return Ok(None) };
                let Some(r) = self.extract_variable_of(argument, owner) else { return Ok(None) };
                let kind = match p.kind {
                    None => EventOccurrencesRange::Unknown,
                    Some(InvocationKind::AtMostOnce) => EventOccurrencesRange::AtMostOnce,
                    Some(InvocationKind::ExactlyOnce) => EventOccurrencesRange::ExactlyOnce,
                    Some(InvocationKind::AtLeastOnce) => EventOccurrencesRange::AtLeastOnce,
                };
                Some(EffectDeclaration::CallsInPlace { parameter_index: r.index, kind })
            }
            EffectType::ReturnsResultOf | EffectType::ReturnsParameter => {
                let Some(argument) = first else { return Ok(None) };
                self.extract_variable_of(argument, owner).map(|_| EffectDeclaration::Other)
            }
        })
    }

    fn load_expression(&self, p: &proto::Expression, owner: &ContractOwner) -> DResult<Option<BooleanExpression>> {
        let primitive_type = primitive_type(p);
        let primitive = self.extract_primitive_expression(p, primitive_type, owner)?;
        let (arguments, kind) = match (p.and_argument.is_empty(), p.or_argument.is_empty()) {
            (false, true) => (&p.and_argument, LogicOperationKind::And),
            (true, false) => (&p.or_argument, LogicOperationKind::Or),
            _ => return Ok(primitive),
        };
        let mut children = Vec::with_capacity(arguments.len() + 1);
        children.extend(primitive);
        for a in arguments {
            match self.load_expression(a, owner)? {
                Some(b) => children.push(b),
                None => return Ok(None),
            }
        }
        // `childs.reduce { acc, e -> KtBinaryLogicExpression(acc, e, kind) }`.
        let mut it = children.into_iter();
        let Some(first) = it.next() else { return Ok(None) };
        Ok(Some(it.fold(first, |acc, e| BooleanExpression::Binary { left: Box::new(acc), right: Box::new(e), kind })))
    }

    fn extract_primitive_expression(&self, p: &proto::Expression, primitive_type: Option<PrimitiveExpressionType>, owner: &ContractOwner) -> DResult<Option<BooleanExpression>> {
        let is_inverted = ExpressionFlags(p.flags()).is_negated();
        let invert = |e: BooleanExpression| if is_inverted { BooleanExpression::Not(Box::new(e)) } else { e };
        Ok(match primitive_type {
            Some(PrimitiveExpressionType::ValueParameterReference | PrimitiveExpressionType::ReceiverReference) => self
                .extract_variable_of(p, owner)
                .filter(|r| r.is_boolean)
                .map(|r| invert(BooleanExpression::BooleanParameter { parameter_index: r.index })),
            Some(PrimitiveExpressionType::Constant) => match p.constant_value {
                Some(ExpressionConstantValue::True) => Some(invert(BooleanExpression::Constant(true))),
                Some(ExpressionConstantValue::False) => Some(invert(BooleanExpression::Constant(false))),
                // `ConeContractConstantValues.NULL` is not a `KtBooleanConstantReference`.
                Some(ExpressionConstantValue::Null) | None => None,
            },
            Some(PrimitiveExpressionType::InstanceCheck) => {
                let Some(r) = self.extract_variable_of(p, owner) else { return Ok(None) };
                let Some(t) = self.table.expression_is_instance_type(p)? else { return Ok(None) };
                let ty = self.types.type_(t)?;
                Some(BooleanExpression::IsInstance { parameter_index: r.index, ty, is_negated: is_inverted })
            }
            Some(PrimitiveExpressionType::NullabilityCheck) => self
                .extract_variable_of(p, owner)
                .map(|r| BooleanExpression::IsNull { parameter_index: r.index, is_negated: is_inverted }),
            None => None,
        })
    }

    /// `extractVariable(proto, owner)`.
    fn extract_variable_of(&self, p: &proto::Expression, owner: &ContractOwner) -> Option<ParameterReference> {
        let reference = p.value_parameter_reference?;
        extract_variable(reference - 1, owner)
    }
}

/// `FirContractDeserializer.extractVariable(valueParameterIndex, owner)`.
fn extract_variable(index: i32, owner: &ContractOwner) -> Option<ParameterReference> {
    let ty = match index {
        -1 => owner.receiver?,
        i if i >= 0 && (i as usize) < owner.value_parameters.len() => owner.value_parameters[i as usize],
        i if i >= 0 => *owner.context_parameters.get(i as usize - owner.value_parameters.len())?,
        _ => return None,
    };
    Some(ParameterReference { index, is_boolean: is_boolean(ty) })
}

#[derive(Clone, Copy)]
enum PrimitiveExpressionType {
    ValueParameterReference,
    ReceiverReference,
    Constant,
    InstanceCheck,
    NullabilityCheck,
}

/// `getPrimitiveType`.
fn primitive_type(p: &proto::Expression) -> Option<PrimitiveExpressionType> {
    let has_type = p.is_instance_type.is_some() || p.is_instance_type_id.is_some();
    let flags = ExpressionFlags(p.flags());
    match p.value_parameter_reference {
        Some(_) if has_type => return Some(PrimitiveExpressionType::InstanceCheck),
        Some(_) if flags.is_null_check_predicate() => return Some(PrimitiveExpressionType::NullabilityCheck),
        _ => {}
    }
    match p.value_parameter_reference {
        Some(r) if r > 0 => Some(PrimitiveExpressionType::ValueParameterReference),
        Some(0) => Some(PrimitiveExpressionType::ReceiverReference),
        Some(_) => None,
        None => p.constant_value.map(|_| PrimitiveExpressionType::Constant),
    }
}
