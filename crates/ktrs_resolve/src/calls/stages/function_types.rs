//! Function type helpers: the parts of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! types/FunctionalTypeUtils.kt (`createFunctionType`, `receiverType`, `returnType`,
//! `valueParameterTypesIncludingReceiver`, `contextParameterTypes`, ...) used by call resolution,
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{attr_flags, Args, Attrs, Projection, TypeId};

fn arg_types(t: TypeId) -> Vec<TypeId> {
    t.lower_bound_if_flexible()
        .type_arguments()
        .iter()
        .map(|p| p.type_or_none().unwrap_or_else(|| tu::standard_types().nullable_any))
        .collect()
}

/// `contextParameterNumberForFunctionType`.
pub fn context_parameter_number(t: TypeId) -> usize {
    tu::attributes(t.lower_bound_if_flexible()).context_function_type_params as usize
}

/// `isExtensionFunctionType` (of the fully expanded type).
pub fn is_extension_function_type(ctx: TypeContext<'_>, t: TypeId) -> bool {
    ctx.is_extension_function_type(t)
}

/// `receiverType(session)`: the receiver of an extension function type.
pub fn receiver_type(ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
    let t = ctx.fully_expanded_type(t);
    if !ctx.is_some_function_type(t) || !ctx.is_extension_function_type(t) {
        return None;
    }
    arg_types(t).get(context_parameter_number(t)).copied()
}

/// `returnType(session)`: the last type argument.
pub fn return_type(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    let t = ctx.fully_expanded_type(t);
    *arg_types(t).last().expect("function type has a return type argument")
}

/// `valueParameterTypesIncludingReceiver(session)`: all type arguments but the return type
/// (context parameters and receiver included).
pub fn value_parameter_types_including_receiver(ctx: TypeContext<'_>, t: TypeId) -> Vec<TypeId> {
    let t = ctx.fully_expanded_type(t);
    let mut v = arg_types(t);
    v.pop();
    v
}

/// `valueParameterTypesWithoutReceivers(session)`.
pub fn value_parameter_types_without_receivers(ctx: TypeContext<'_>, t: TypeId) -> Vec<TypeId> {
    let t = ctx.fully_expanded_type(t);
    let mut v = value_parameter_types_including_receiver(ctx, t);
    let drop = context_parameter_number(t) + usize::from(ctx.is_extension_function_type(t));
    v.drain(..drop.min(v.len()));
    v
}

/// `contextParameterTypes(session)`.
pub fn context_parameter_types(ctx: TypeContext<'_>, t: TypeId) -> Vec<TypeId> {
    let t = ctx.fully_expanded_type(t);
    if !ctx.is_some_function_type(t) {
        return Vec::new();
    }
    let n = context_parameter_number(t);
    arg_types(t).into_iter().take(n).collect()
}

/// `createFunctionType(kind, parameters, receiverType, rawReturnType, contextParameters, isNullable)`.
pub fn create_function_type(kind: FunctionTypeKind, parameters: &[TypeId], receiver_type: Option<TypeId>, return_type: TypeId, context_parameters: &[TypeId], nullable: bool) -> TypeId {
    let mut args: Args = Args::new();
    args.extend(context_parameters.iter().map(|t| Projection::Invariant(*t)));
    if let Some(r) = receiver_type {
        args.push(Projection::Invariant(r));
    }
    args.extend(parameters.iter().map(|t| Projection::Invariant(*t)));
    args.push(Projection::Invariant(return_type));
    let class = kind.numbered_class_id(args.len() - 1);
    let mut attrs = Attrs::default();
    if !context_parameters.is_empty() {
        attrs.context_function_type_params = context_parameters.len() as u8;
    }
    if receiver_type.is_some() {
        attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
    }
    TypeId::class_with_attrs(class, args, nullable, attrs)
}

/// `removeParameterNameAnnotation()`.
pub fn remove_parameter_name_annotation(t: TypeId) -> TypeId {
    let a = t.attrs();
    if a.parameter_name.is_none() && a.flags & attr_flags::PARAMETER_NAME == 0 {
        return t;
    }
    let mut attrs = a.clone();
    attrs.parameter_name = None;
    attrs.flags &= !attr_flags::PARAMETER_NAME;
    t.with_attrs(attrs)
}

/// `customFunctionTypeToSimpleFunctionType(session)`: `SuspendFunctionN<...>` → `FunctionN<...>`.
pub fn custom_function_type_to_simple_function_type(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    let t = ctx.fully_expanded_type(t).lower_bound_if_flexible();
    let Some(kind) = ctx.function_type_kind(t) else { return t };
    let non_reflect = kind.non_reflect_kind();
    let n = t.type_arguments().len() - 1;
    let simple = match non_reflect {
        FunctionTypeKind::SuspendFunction => FunctionTypeKind::Function,
        k => k,
    };
    let ktrs_sema::types::TypeKind::Class { args, nullable, .. } = t.kind() else { return t };
    TypeId::class_with_attrs(simple.numbered_class_id(n), args.clone(), *nullable, t.attrs().clone())
}
