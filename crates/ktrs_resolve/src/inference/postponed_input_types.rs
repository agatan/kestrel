//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/PostponedArgumentInputTypesResolver.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The K1-only `fixNextReadyVariableForParameterTypeIfNeeded` is omitted.

use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::typesystem::attrs;
use ktrs_sema::typesystem::{TypeConstructor, TypeContext};
use ktrs_sema::types::{Attrs, Projection, TypeId, TypeVarId};

use crate::inference::completion::ConstraintSystemCompletionMode;
use crate::inference::dependency_provider::TypeVariableDependencyInformationProvider;
use crate::inference::fixation_finder::{find_first_variable_for_fixation, VariableForFixation};
use crate::inference::model::constraint::ConstraintKind;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::postponed::{same_atom, FunctionLikeAtomMarker, PostponedAtomWithRevisableExpectedType, PostponedResolvedAtomMarker, RevisableAtomKind};
use crate::inference::result_type_resolver::{find_result_type, ResolveDirection};

/// `PostponedArgumentInputTypesResolver.TypeWithKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TypeWithKind {
    pub type_: TypeId,
    pub direction: ConstraintKind,
}

impl TypeWithKind {
    fn upper(t: TypeId) -> Self {
        TypeWithKind { type_: t, direction: ConstraintKind::Upper }
    }
}

/// `ParameterTypesInfo`.
struct ParameterTypesInfo {
    parameters_from_declaration: Option<Vec<Option<TypeId>>>,
    parameters_from_declaration_of_related_lambdas: Vec<Vec<Option<TypeId>>>,
    parameters_from_constraints: Vec<Vec<TypeWithKind>>,
    annotations: Option<Attrs>,
    is_extension_function: bool,
    context_parameter_count: usize,
    function_type_kind: FunctionTypeKind,
    is_nullable: bool,
}

/// `ParameterInfoFromRelatedLambdas`.
struct ParameterInfoFromRelatedLambdas {
    /// Set of lists of known parameter types (aligned with a null prefix for absent extension receivers).
    parameter_types_from_declaration_of_related_lambdas: Vec<Vec<Option<TypeId>>>,
    is_there_extension_function_among_related_lambdas: bool,
    context_parameter_count_from_function_expression: usize,
    max_parameter_count: usize,
    is_any_argument_suspend: bool,
}

fn push_distinct<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

fn expected_type_variable(ctx: TypeContext<'_>, c: &NewConstraintSystemImpl<'_>, argument: &dyn PostponedResolvedAtomMarker) -> Option<TypeVarId> {
    match ctx.type_constructor(argument.expected_type()?) {
        TypeConstructor::TypeVariable(v) if c.not_fixed_type_variables().contains_key(&v) => Some(v),
        _ => None,
    }
}

/// `VariableWithConstraints.findFunctionalTypesInConstraints(variableDependencyProvider)`.
fn find_functional_types_in_constraints(
    c: &NewConstraintSystemImpl<'_>,
    variable: TypeVarId,
    variable_dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Vec<TypeWithKind> {
    let ctx = c.ctx();
    let mut dependent_variables: Vec<TypeVarId> =
        variable_dependency_provider.get_shallowly_dependent_variables(variable).map(|s| s.iter().copied().collect()).unwrap_or_default();
    push_distinct(&mut dependent_variables, variable);

    let mut result = Vec::new();
    for t in dependent_variables {
        let Some(vwc) = c.not_fixed_type_variables().get(&t) else { continue };
        for constraint in vwc.constraints_snapshot() {
            if ctx.is_builtin_function_type_or_subtype(constraint.type_) {
                result.push(TypeWithKind { type_: ctx.get_function_type_from_supertypes(constraint.type_), direction: constraint.kind });
            }
        }
    }
    result
}

fn extract_parameter_types_info(
    c: &NewConstraintSystemImpl<'_>,
    argument: &dyn PostponedAtomWithRevisableExpectedType,
    postponed_arguments: &[&dyn PostponedAtomWithRevisableExpectedType],
    variable_dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Option<ParameterTypesInfo> {
    let ctx = c.ctx();
    let variable = expected_type_variable(ctx, c, argument)?;
    let functional_types_from_constraints = find_functional_types_in_constraints(c, variable, variable_dependency_provider);

    // Don't create functional expected type for further error reporting about a different number of arguments
    let mut distinct_counts: Vec<usize> = Vec::new();
    for t in &functional_types_from_constraints {
        push_distinct(&mut distinct_counts, ctx.arguments_count(t.type_));
    }
    if distinct_counts.len() > 1 {
        return None;
    }

    let parameter_types_from_declaration = match argument.revisable_kind() {
        RevisableAtomKind::Lambda(l) => l.parameter_types_from_declaration(),
        RevisableAtomKind::CallableReference { .. } => None,
    };

    let mut parameter_types_from_constraints: Vec<Vec<TypeWithKind>> = Vec::new();
    for type_with_kind in &functional_types_from_constraints {
        // We should use opposite kind as lambda's parameters are contravariant
        let params: Vec<TypeWithKind> = ctx
            .extract_arguments_for_function_type_or_subtype(type_with_kind.type_)
            .into_iter()
            .map(|it| TypeWithKind { type_: it, direction: type_with_kind.direction.opposite() })
            .collect();
        push_distinct(&mut parameter_types_from_constraints, params);
    }

    let annotations = functional_types_from_constraints
        .iter()
        .map(|it| ktrs_sema::typesystem::type_utils::attributes(it.type_).into_owned())
        .reduce(|a, b| attrs::add(&a, &b))
        .filter(|a| !a.is_empty());

    let extension_function_type_present_in_constraints = functional_types_from_constraints.iter().any(|it| ctx.is_extension_function_type(it.type_));
    let context_parameter_count_from_constraints = functional_types_from_constraints.iter().map(|it| ctx.context_parameter_count(it.type_)).max().unwrap_or(0);

    // An extension function flag can only come from a declaration of anonymous function: `select({ this + it }, fun Int.(x: Int) = 10)`
    let related = compute_parameter_info_from_related_lambdas(
        c,
        argument,
        postponed_arguments,
        variable_dependency_provider,
        extension_function_type_present_in_constraints,
        context_parameter_count_from_constraints,
        &parameter_types_from_constraints,
        parameter_types_from_declaration.as_deref(),
    );

    let mut function_type_kind: Option<FunctionTypeKind> = None;
    let mut is_nullable = false;
    if !functional_types_from_constraints.is_empty() {
        is_nullable = true;
        for fun_type in &functional_types_from_constraints {
            if function_type_kind.is_none() {
                if let Some(k) = ctx.function_type_kind_of(fun_type.type_) {
                    if !matches!(k, FunctionTypeKind::Function | FunctionTypeKind::KFunction) {
                        function_type_kind = Some(k);
                    }
                }
            }
            if is_nullable && !ctx.is_marked_nullable(fun_type.type_) {
                is_nullable = false;
            }
            if function_type_kind.is_some() && !is_nullable {
                break;
            }
        }
    }
    if function_type_kind.is_none() && related.is_any_argument_suspend {
        function_type_kind = Some(FunctionTypeKind::SuspendFunction);
    }

    let is_lambda = argument.is_lambda();
    let is_extension_function = related.is_there_extension_function_among_related_lambdas || extension_function_type_present_in_constraints;
    let context_parameter_count = context_parameter_count_from_constraints.max(related.context_parameter_count_from_function_expression);
    let extra_parameter_count = usize::from(is_extension_function) + context_parameter_count;

    let parameters_from_declaration = match parameter_types_from_declaration {
        Some(p) if is_lambda && extra_parameter_count > 0 && p.len() + extra_parameter_count == related.max_parameter_count => {
            let mut v = vec![None; extra_parameter_count];
            v.extend(p);
            Some(v)
        }
        p => p,
    };

    Some(ParameterTypesInfo {
        parameters_from_declaration,
        parameters_from_declaration_of_related_lambdas: related.parameter_types_from_declaration_of_related_lambdas,
        parameters_from_constraints: parameter_types_from_constraints,
        annotations,
        is_extension_function,
        context_parameter_count,
        function_type_kind: function_type_kind.unwrap_or(FunctionTypeKind::Function),
        is_nullable,
    })
}

#[allow(clippy::too_many_arguments)]
fn compute_parameter_info_from_related_lambdas(
    c: &NewConstraintSystemImpl<'_>,
    argument: &dyn PostponedAtomWithRevisableExpectedType,
    postponed_arguments: &[&dyn PostponedAtomWithRevisableExpectedType],
    dependency_provider: &TypeVariableDependencyInformationProvider,
    extension_function_type_present_in_constraints: bool,
    context_parameter_count: usize,
    parameter_types_from_constraints: &[Vec<TypeWithKind>],
    parameter_types_from_declaration: Option<&[Option<TypeId>]>,
) -> ParameterInfoFromRelatedLambdas {
    let ctx = c.ctx();
    let mut is_any_function_expression_with_receiver = false;
    let mut context_parameter_count_from_function_expression = 0;
    let mut is_any_argument_suspend = false;

    // For each lambda/function expression: (list of parameter types (for lambdas, without receiver), is lambda)
    let mut parameter_types_from_declaration_of_related_lambdas: Vec<(Vec<Option<TypeId>>, bool)> = Vec::new();
    if let Some(argument_expected_type) = argument.expected_type() {
        let argument_expected_type_constructor = ctx.type_constructor(argument_expected_type);
        for another_argument in postponed_arguments {
            if same_atom(*another_argument, argument) {
                continue;
            }
            let RevisableAtomKind::Lambda(another_lambda) = another_argument.revisable_kind() else { continue };
            let Some(another_expected_type) = another_argument.expected_type() else { continue };
            let another_argument_expected_type_constructor = ctx.type_constructor(another_expected_type);
            let dependent = match (argument_expected_type_constructor, another_argument_expected_type_constructor) {
                (TypeConstructor::TypeVariable(a), TypeConstructor::TypeVariable(b)) => dependency_provider.are_variables_dependent_shallowly(a, b),
                (a, b) => a == b,
            };
            if !dependent {
                continue;
            }
            is_any_function_expression_with_receiver = is_any_function_expression_with_receiver || another_argument.is_function_expression_with_receiver();
            let n = another_argument.context_parameter_count_of_function_expression();
            if n > 0 {
                context_parameter_count_from_function_expression = n;
            }
            is_any_argument_suspend = is_any_argument_suspend || another_argument.is_suspend();

            if let Some(p) = another_lambda.parameter_types_from_declaration() {
                parameter_types_from_declaration_of_related_lambdas.push((p, another_argument.is_lambda()));
            }
        }
    }

    let max_parameter_count = parameter_types_from_constraints
        .iter()
        .map(|it| it.len())
        .max()
        .unwrap_or(0)
        .max(parameter_types_from_declaration_of_related_lambdas.iter().map(|it| it.0.len()).max().unwrap_or(0))
        .max(parameter_types_from_declaration.map(|p| p.len()).unwrap_or(0));

    let extra_parameter_count = usize::from(extension_function_type_present_in_constraints || is_any_function_expression_with_receiver)
        + context_parameter_count.max(context_parameter_count_from_function_expression);

    let mut declared_parameter_types: Vec<Vec<Option<TypeId>>> = Vec::new();
    for (types, is_lambda) in parameter_types_from_declaration_of_related_lambdas {
        let aligned = if is_lambda && extra_parameter_count > 0 && types.len() + extra_parameter_count == max_parameter_count {
            let mut v = vec![None; extra_parameter_count];
            v.extend(types);
            v
        } else {
            types
        };
        push_distinct(&mut declared_parameter_types, aligned);
    }

    ParameterInfoFromRelatedLambdas {
        parameter_types_from_declaration_of_related_lambdas: declared_parameter_types,
        is_there_extension_function_among_related_lambdas: is_any_function_expression_with_receiver,
        context_parameter_count_from_function_expression,
        max_parameter_count,
        is_any_argument_suspend,
    }
}

fn create_type_variable_for_return_type(c: &mut NewConstraintSystemImpl<'_>, argument: &dyn PostponedAtomWithRevisableExpectedType) -> TypeVarId {
    let v = match argument.revisable_kind() {
        RevisableAtomKind::Lambda(_) => c.components.util.create_type_variable_for_lambda_return_type(),
        RevisableAtomKind::CallableReference { .. } => c.components.util.create_type_variable_for_callable_reference_return_type(),
    };
    c.register_variable(v);
    v
}

fn create_type_variable_for_parameter_type(c: &mut NewConstraintSystemImpl<'_>, argument: &dyn PostponedAtomWithRevisableExpectedType, index: usize) -> TypeVarId {
    let v = match argument.revisable_kind() {
        RevisableAtomKind::Lambda(_) => c.components.util.create_type_variable_for_lambda_parameter_type(index),
        RevisableAtomKind::CallableReference { .. } => c.components.util.create_type_variable_for_callable_reference_parameter_type(index),
    };
    c.register_variable(v);
    v
}

fn create_type_variables_for_parameters(
    c: &mut NewConstraintSystemImpl<'_>,
    argument: &dyn PostponedAtomWithRevisableExpectedType,
    parameter_types: &[Vec<Option<TypeWithKind>>],
) -> Vec<TypeVarId> {
    let Some(first) = parameter_types.first() else { return Vec::new() };
    let ctx = c.ctx();
    let mut result = Vec::with_capacity(first.len());
    for index in 0..first.len() {
        let parameter_type_variable = create_type_variable_for_parameter_type(c, argument, index);
        let default_type = ctx.type_variable_default_type(parameter_type_variable);
        for types in parameter_types {
            if c.fixed_type_variables().contains_key(&parameter_type_variable) {
                break;
            }
            let Some(type_with_kind) = types.get(index).copied().flatten() else { continue };
            let position = argument.create_argument_constraint_position();
            match type_with_kind.direction {
                ConstraintKind::Equality => c.add_equality_constraint(default_type, type_with_kind.type_, position),
                ConstraintKind::Upper => c.add_subtype_constraint(default_type, type_with_kind.type_, position),
                ConstraintKind::Lower => c.add_subtype_constraint(type_with_kind.type_, default_type, position),
            }
        }
        result.push(parameter_type_variable);
    }
    result
}

fn compute_resulting_functional_constructor(
    c: &mut NewConstraintSystemImpl<'_>,
    argument: &dyn PostponedAtomWithRevisableExpectedType,
    parameters_number: usize,
    function_type_kind: FunctionTypeKind,
) -> TypeConstructor {
    let ctx = c.ctx();
    let expected_type = argument.expected_type().unwrap_or_else(|| panic!("Postponed argument's expected type must not be null"));
    match argument.revisable_kind() {
        RevisableAtomKind::Lambda(_) => ctx.get_non_reflect_function_type_constructor(parameters_number, function_type_kind),
        RevisableAtomKind::CallableReference { .. } => {
            let TypeConstructor::TypeVariable(v) = ctx.type_constructor(expected_type) else { panic!("expected type variable: {:?}", expected_type) };
            let computed_result_type = find_result_type(c, v, ResolveDirection::ToSupertype);
            // Avoid KFunction<...>/Function<...> types
            if ctx.is_builtin_function_type_or_subtype(computed_result_type) && ctx.arguments_count(computed_result_type) > 1 {
                ctx.type_constructor(computed_result_type)
            } else {
                ctx.get_reflect_function_type_constructor(parameters_number, function_type_kind)
            }
        }
    }
}

fn compute_type_variable_path_inside_given_type(
    ctx: TypeContext<'_>,
    t: TypeId,
    target_variable: TypeConstructor,
    path: &mut Vec<(TypeConstructor, usize)>,
) -> Option<Vec<(TypeConstructor, usize)>> {
    let type_constructor = ctx.type_constructor(t);
    if type_constructor == target_variable {
        return Some(Vec::new());
    }
    for i in 0..ctx.arguments_count(t) {
        let Some(argument_type) = ctx.get_argument(t, i).type_or_none() else { continue };
        if ctx.type_constructor(argument_type) == target_variable {
            let mut r = path.clone();
            r.push((type_constructor, i));
            return Some(r);
        } else if ctx.arguments_count(argument_type) != 0 {
            path.push((type_constructor, i));
            if let Some(r) = compute_type_variable_path_inside_given_type(ctx, argument_type, target_variable, path) {
                return Some(r);
            }
            path.pop();
        }
    }
    None
}

fn select_first_related_variable(
    c: &NewConstraintSystemImpl<'_>,
    variables: &[TypeVarId],
    target_variable: TypeVarId,
    variable_dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Option<TypeVarId> {
    // Upstream: `getDeeplyDependentVariables(v).orEmpty() + getShallowlyDependentVariables(v)`. The
    // second operand is a nullable set, so Kotlin resolves `Set<T>.plus(element: T)` with
    // `T := Any?` and adds the set itself as one element: only the deep dependencies count.
    let deep = variable_dependency_provider.get_deeply_dependent_variables(target_variable);
    variables.iter().copied().find(|it| deep.is_some_and(|s| s.contains(it)) && c.not_fixed_type_variables().contains_key(it))
}

fn build_new_functional_expected_type(
    c: &mut NewConstraintSystemImpl<'_>,
    argument: &dyn PostponedAtomWithRevisableExpectedType,
    parameter_types_info: ParameterTypesInfo,
    variable_dependency_provider: &TypeVariableDependencyInformationProvider,
    top_level_type_variables: &[TypeVarId],
) -> Option<TypeId> {
    let ctx = c.ctx();
    let expected_type = argument.expected_type()?;
    let expected_type_constructor = ctx.type_constructor(expected_type);
    let TypeConstructor::TypeVariable(expected_variable) = expected_type_constructor else { return None };
    if !c.not_fixed_type_variables().contains_key(&expected_variable) {
        return None;
    }

    let related_top_level_variable = select_first_related_variable(c, top_level_type_variables, expected_variable, variable_dependency_provider);
    let path_from_related_top_level_variable = related_top_level_variable.and_then(|v| {
        let constraint_types: Vec<TypeId> = {
            let mut v2: Vec<TypeId> = Vec::new();
            for it in c.not_fixed_type_variables().get(&v).expect("not fixed").constraints_snapshot() {
                push_distinct(&mut v2, it.type_);
            }
            v2
        };
        let containing_type = constraint_types.into_iter().find(|t| ctx.contains(*t, &mut |it| ctx.type_constructor(it) == expected_type_constructor))?;
        compute_type_variable_path_inside_given_type(ctx, containing_type, expected_type_constructor, &mut Vec::new())
    });

    match (&path_from_related_top_level_variable, related_top_level_variable) {
        (Some(path), Some(v)) => {
            // try to take from the cache of functional types by paths from a top level type variable
            if let Some(t) = c.get_built_functional_expected_type_for_postponed_argument_by_path(v, path) {
                return Some(t);
            }
        }
        _ => {
            // try to take from the cache of functional types by expected types
            if let Some(t) = c.get_built_functional_expected_type_for_postponed_argument(expected_variable) {
                return Some(t);
            }
        }
    }

    let parameters_from_constraints = &parameter_types_info.parameters_from_constraints;
    // null for extension parameter has been added in different place already
    let parameters_from_declaration = &parameter_types_info.parameters_from_declaration;

    let are_all_parameter_types_specified = parameters_from_declaration.as_ref().is_some_and(|p| !p.is_empty() && p.iter().all(|it| it.is_some()));
    let is_extension_function = parameter_types_info.is_extension_function;
    let context_parameter_count = parameter_types_info.context_parameter_count;
    let mut parameters_from_declarations = parameter_types_info.parameters_from_declaration_of_related_lambdas.clone();
    if let Some(p) = parameters_from_declaration {
        push_distinct(&mut parameters_from_declarations, p.clone());
    }

    // We shouldn't create synthetic functional type if all lambda's parameter types are specified explicitly
    if are_all_parameter_types_specified
        && !is_extension_function
        && !argument.is_function_expression()
        && context_parameter_count == 0
        && parameter_types_info.function_type_kind == FunctionTypeKind::Function
    {
        return None;
    }

    // A set: lists from constraints and from declarations are deduplicated together.
    let mut all_parameter_types: Vec<Vec<Option<TypeWithKind>>> = Vec::new();
    for ps in parameters_from_constraints {
        push_distinct(&mut all_parameter_types, ps.iter().map(|t| Some(*t)).collect());
    }
    for parameters in &parameters_from_declarations {
        push_distinct(&mut all_parameter_types, parameters.iter().map(|it| it.map(TypeWithKind::upper)).collect());
    }

    if all_parameter_types.is_empty() && parameter_types_info.function_type_kind == FunctionTypeKind::Function {
        return None;
    }

    let variables_for_parameter_types = create_type_variables_for_parameters(c, argument, &all_parameter_types);
    let variable_for_return_type = create_type_variable_for_return_type(c, argument);

    let mut registered = variables_for_parameter_types.clone();
    registered.push(variable_for_return_type);
    argument.add_registered_type_variables(&registered);

    let functional_constructor =
        compute_resulting_functional_constructor(c, argument, variables_for_parameter_types.len(), parameter_types_info.function_type_kind);

    let are_parameters_number_in_declaration_and_constraints_equal = parameters_from_declaration
        .as_ref()
        .is_some_and(|d| !d.is_empty() && parameters_from_constraints.first().is_some_and(|c0| d.len() == c0.len()));

    // We need to exclude further considering a postponed argument as an extension function
    // to support cases with explicitly specified receiver as a value parameter (only if all parameter types are specified)
    // Example: `val x: String.() -> Int = id { x: String -> 42 }`
    let should_discriminate_extension_function_annotation =
        is_extension_function && are_all_parameter_types_specified && are_parameters_number_in_declaration_and_constraints_equal;

    // We need to add an extension function annotation for anonymous functions with an explicitly specified receiver
    // Example: `val x = id(fun String.() = this)`
    let mut arguments: Vec<Projection> = variables_for_parameter_types.iter().map(|v| Projection::Invariant(ctx.type_variable_default_type(*v))).collect();
    arguments.push(Projection::Invariant(ctx.type_variable_default_type(variable_for_return_type)));
    let is_extension = if should_discriminate_extension_function_annotation {
        false
    } else if argument.is_function_expression_with_receiver() {
        true
    } else {
        parameter_types_info.is_extension_function
    };
    let context_count = context_parameter_count.max(argument.context_parameter_count_of_function_expression());
    let new_expected_type = ctx.create_simple_type(
        functional_constructor,
        &arguments,
        parameter_types_info.is_nullable,
        is_extension,
        u8::try_from(context_count).expect("context parameter count"),
        parameter_types_info.annotations.clone(),
    );

    c.add_subtype_constraint(new_expected_type, expected_type, argument.create_argument_constraint_position());

    match (path_from_related_top_level_variable, related_top_level_variable) {
        (Some(path), Some(v)) => c.put_built_functional_expected_type_for_postponed_argument_by_path(v, path, new_expected_type),
        _ => c.put_built_functional_expected_type_for_postponed_argument(expected_variable, new_expected_type),
    }
    Some(new_expected_type)
}

/// `collectParameterTypesAndBuildNewExpectedTypes(postponedArguments, completionMode, dependencyProvider, topLevelTypeVariables)`.
pub fn collect_parameter_types_and_build_new_expected_types(
    c: &mut NewConstraintSystemImpl<'_>,
    postponed_arguments: &[&dyn PostponedAtomWithRevisableExpectedType],
    completion_mode: ConstraintSystemCompletionMode,
    dependency_provider: &TypeVariableDependencyInformationProvider,
    top_level_type_variables: &[TypeVarId],
) -> bool {
    // We can collect parameter types from declaration in any mode, they can't change during completion.
    for argument in postponed_arguments {
        let RevisableAtomKind::Lambda(lambda) = argument.revisable_kind() else { continue };
        if lambda.parameter_types_from_declaration().is_some() {
            continue;
        }
        lambda.update_parameter_types_from_declaration(lambda.extract_lambda_parameter_types_from_declaration());
    }

    postponed_arguments.iter().any(|argument| {
        // We can build new functional expected types in partial mode only for anonymous functions,
        // because more exact type can't appear from constraints in full mode (anonymous functions have fully explicit declaration).
        if completion_mode == ConstraintSystemCompletionMode::Partial && !argument.is_function_expression() {
            return false;
        }
        if argument.revised_expected_type().is_some() {
            return false;
        }
        let Some(parameter_types_info) = extract_parameter_types_info(c, *argument, postponed_arguments, dependency_provider) else { return false };
        let Some(new_expected_type) = build_new_functional_expected_type(c, *argument, parameter_types_info, dependency_provider, top_level_type_variables) else {
            return false;
        };
        argument.revise_expected_type(new_expected_type);
        true
    })
}

fn get_all_deeply_related_type_variables(
    c: &NewConstraintSystemImpl<'_>,
    t: TypeId,
    variable_dependency_provider: &TypeVariableDependencyInformationProvider,
    type_variable_collector: &mut Vec<TypeVarId>,
) {
    let ctx = c.ctx();
    match ctx.type_constructor(t) {
        TypeConstructor::TypeVariable(v) => {
            push_distinct(type_variable_collector, v);
            if let Some(related) = variable_dependency_provider.get_deeply_dependent_variables(v) {
                for r in related {
                    push_distinct(type_variable_collector, *r);
                }
            }
        }
        _ if ctx.arguments_count(t) > 0 => {
            for type_argument in ctx.lower_bound_if_flexible(t).type_arguments() {
                if let Some(argument_type) = type_argument.type_or_none() {
                    get_all_deeply_related_type_variables(c, argument_type, variable_dependency_provider, type_variable_collector);
                }
            }
        }
        _ => {}
    }
}

/// `findNextReadyVariableForParameterType(argument, postponedArguments, topLevelType, completionMode, dependencyProvider)`.
pub fn find_next_ready_variable_for_parameter_type(
    c: &NewConstraintSystemImpl<'_>,
    argument: &dyn FunctionLikeAtomMarker,
    postponed_arguments: &[&dyn PostponedResolvedAtomMarker],
    top_level_type: TypeId,
    completion_mode: ConstraintSystemCompletionMode,
    dependency_provider: &TypeVariableDependencyInformationProvider,
) -> Option<VariableForFixation> {
    let ctx = c.ctx();
    let expected_type = expected_function_type(c, argument)?;
    let lexicographic = c.components.features.lexicographic_variable_readiness_calculation;
    if lexicographic {
        if let Some(r) = argument.as_revisable() {
            match r.revisable_kind() {
                crate::inference::postponed::RevisableAtomKind::Lambda(_) => return None,
                crate::inference::postponed::RevisableAtomKind::CallableReference { needs_resolution: false } => return None,
                _ => {}
            }
        }
    }
    let types = if lexicographic { argument.input_types().into_iter().collect() } else { ctx.extract_arguments_for_function_type_or_subtype(expected_type) };
    find_next_variable_for_parameter_type(c, &types, dependency_provider, postponed_arguments, completion_mode, top_level_type)
}

/// `PostponedResolvedAtomMarker.expectedFunctionType()`.
fn expected_function_type(c: &NewConstraintSystemImpl<'_>, atom: &dyn FunctionLikeAtomMarker) -> Option<TypeId> {
    let ctx = c.ctx();
    let expected_type = atom.as_revisable().and_then(|r| r.revised_expected_type()).or(atom.expected_type())?;
    if ctx.is_some_function_type(expected_type) {
        Some(expected_type)
    } else {
        None
    }
}

fn find_next_variable_for_parameter_type(
    c: &NewConstraintSystemImpl<'_>,
    types: &[TypeId],
    dependency_provider: &TypeVariableDependencyInformationProvider,
    postponed_arguments: &[&dyn PostponedResolvedAtomMarker],
    completion_mode: ConstraintSystemCompletionMode,
    top_level_type: TypeId,
) -> Option<VariableForFixation> {
    let outer_type_variables = c.outer_type_variables().unwrap_or_default();
    let mut related_variables = Vec::new();
    for t in types {
        let mut collected = Vec::new();
        get_all_deeply_related_type_variables(c, *t, dependency_provider, &mut collected);
        related_variables.extend(collected);
    }
    related_variables.retain(|it| !outer_type_variables.contains(it));
    find_first_variable_for_fixation(c, &related_variables, postponed_arguments, completion_mode, top_level_type)
}
