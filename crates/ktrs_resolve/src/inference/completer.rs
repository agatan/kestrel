//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/ConstraintSystemCompleter.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The FIR-specific parts (the `ConeResolutionAtom` tree walked by
//! `processCandidatesAndPostponedAtoms`, the analysis of lambdas / callable references /
//! collection literals, the transformation of a lambda atom with a revised expected type) are
//! provided by body resolution through `CompletionHost`.

use std::rc::Rc;

use ktrs_sema::types::{ErrorKind, TypeId, TypeVarId, TypeVarKind};

use crate::inference::completion::{
    find_postponed_argument_with_fixed_input_types, find_postponed_argument_with_revisable_expected_type, find_remaining_not_analyzed_postponed_argument,
    has_lambda_to_analyze, ConstraintSystemCompletionMode,
};
use crate::inference::dependency_provider::TypeVariableDependencyInformationProvider;
use crate::inference::fixation_finder::{find_first_variable_for_fixation, VariableForFixation};
use crate::inference::model::position::{ConstraintPosition, ConstraintSystemError, ElementRef};
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::inference::postponed::{ConePostponedAtomKind, FunctionLikeAtomMarker, PostponedAtomWithRevisableExpectedType, PostponedResolvedAtomMarker};
use crate::inference::postponed_input_types::{collect_parameter_types_and_build_new_expected_types, find_next_ready_variable_for_parameter_type};
use crate::inference::result_type_resolver::{find_result_type, ResolveDirection};

/// A shared postponed atom (`ConePostponedResolvedAtom`).
pub type AtomRef = Rc<dyn PostponedResolvedAtomMarker>;

/// What `ConstraintSystemCompleter` needs from body resolution: the top-level atoms of the
/// call tree being completed and the `PostponedAtomAnalyzer`.
pub trait CompletionHost {
    /// `StateForAtomWithExpectedTypeAsStaticReceiver<*>`.
    type StaticReceiverState: Clone;

    /// `getOrderedNotAnalyzedPostponedArguments(topLevelAtoms)`: not analyzed postponed atoms
    /// in `processCandidatesAndPostponedAtoms` order.
    fn ordered_not_analyzed_postponed_arguments(&self) -> Vec<AtomRef>;

    /// The type variables of the call tree in `processCandidatesAndPostponedAtoms` order: each
    /// candidate's fresh variables, `typeVariableForLambdaReturnType` of resolved lambdas and
    /// the registered type variables of atoms with revisable expected types. Duplicates and
    /// fixed variables are filtered by the completer (`getOrderedAllTypeVariables`).
    fn ordered_type_variables(&self) -> Vec<TypeVarId>;

    /// `findStatementOfFirstAtomWithVariable(typeVariable, topLevelAtoms)`.
    fn find_statement_of_first_atom_with_variable(&self, type_variable: TypeVarId) -> Option<ElementRef>;

    /// `topLevelAtoms.firstOrNull()?.expression`.
    fn first_top_level_atom_expression(&self) -> Option<ElementRef>;

    /// `PostponedAtomAnalyzer.analyze(atom: ConeFunctionLikeAtom, withPCLASession)`.
    fn analyze(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, with_pcla_session: bool);

    /// `PostponedAtomAnalyzer.analyze(atom: ConeContextSensitiveAlternativeForQualifierAtom)`.
    fn analyze_context_sensitive_alternative(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef);

    /// `PostponedAtomAnalyzer.analyze(state: StateForAtomWithExpectedTypeAsStaticReceiver<*>)`.
    fn analyze_static_receiver_state(&mut self, c: &mut NewConstraintSystemImpl<'_>, state: Self::StaticReceiverState);

    /// `findFirstAtomWithExpectedTypeAsStaticReceiverForFixation(postponedArguments, context, dependencyProvider)`:
    /// the maximal state and whether it is `StateForAtomWithExpectedTypeAsStaticReceiver.NonTvExpected`.
    fn find_first_atom_with_expected_type_as_static_receiver_for_fixation(
        &self,
        c: &NewConstraintSystemImpl<'_>,
        postponed_arguments: &[AtomRef],
        dependency_provider: &TypeVariableDependencyInformationProvider,
    ) -> Option<(Self::StaticReceiverState, bool)>;

    /// `ConeLambdaWithTypeVariableAsExpectedTypeAtom.transformToResolvedLambda(csBuilder, context, revisedExpectedType)`.
    fn transform_to_resolved_lambda(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, revised_expected_type: TypeId);

    /// `languageVersionSettings.getFlag(AnalysisFlags.ideMode)`.
    fn is_ide_mode(&self) -> bool {
        false
    }
}

/// `ConstraintSystemCompleter.AnalyzerWithLambdaTracker`.
struct AnalyzerWithLambdaTracker<'h, H> {
    analyzer: &'h mut H,
    stop_at_first_lambda: bool,
    had_lambda_to_stop_after: bool,
}

impl<H: CompletionHost> AnalyzerWithLambdaTracker<'_, H> {
    fn analyze(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, with_pcla_session: bool) {
        if self.stop_at_first_lambda && atom.cone_kind().is_lambda_atom() {
            self.had_lambda_to_stop_after = true;
            return;
        }
        self.analyzer.analyze(c, atom, with_pcla_session);
    }
}

fn function_like_list(atoms: &[AtomRef]) -> Vec<&dyn FunctionLikeAtomMarker> {
    atoms.iter().filter_map(|a| a.as_function_like()).collect()
}

fn revisable_list(atoms: &[AtomRef]) -> Vec<&dyn PostponedAtomWithRevisableExpectedType> {
    atoms.iter().filter_map(|a| a.as_revisable()).collect()
}

fn marker_list(atoms: &[AtomRef]) -> Vec<&dyn PostponedResolvedAtomMarker> {
    atoms.iter().map(|a| &**a).collect()
}

/// Finds the shared atom behind a borrowed view of it.
fn atom_ref_of<A: ?Sized>(atoms: &[AtomRef], view: &A) -> AtomRef {
    atoms
        .iter()
        .find(|a| std::ptr::addr_eq(Rc::as_ptr(a), view as *const A))
        .cloned()
        .expect("postponed atom from the list")
}

/// `ConstraintSystemCompleter.complete(c, completionMode, topLevelAtoms, candidateReturnType, context, analyzer, isUntilFirstLambda)`.
pub fn complete<H: CompletionHost>(
    c: &mut NewConstraintSystemImpl<'_>,
    completion_mode: ConstraintSystemCompletionMode,
    candidate_return_type: TypeId,
    host: &mut H,
    is_until_first_lambda: bool,
) {
    run_completion(c, completion_mode, candidate_return_type, host, is_until_first_lambda);
}

fn run_completion<H: CompletionHost>(
    c: &mut NewConstraintSystemImpl<'_>,
    completion_mode: ConstraintSystemCompletionMode,
    top_level_type: TypeId,
    given_analyzer: &mut H,
    // Only true for ELA
    is_until_first_lambda: bool,
) {
    let ctx = c.ctx();
    let features = c.components.features;
    let top_level_type_variables = ctx.extract_type_variables(top_level_type);
    let mut analyzer = AnalyzerWithLambdaTracker { analyzer: given_analyzer, stop_at_first_lambda: is_until_first_lambda, had_lambda_to_stop_after: false };

    'completion: loop {
        if analyzer.had_lambda_to_stop_after {
            return;
        }
        if completion_mode.should_fork_point_constraints_be_resolved() {
            c.resolve_fork_points_constraints();
        }

        // TODO upstream: This is very slow, KT-59680
        let postponed_arguments = analyzer.analyzer.ordered_not_analyzed_postponed_arguments();
        let postponed_atoms_depending_on_function_type: Vec<AtomRef> =
            postponed_arguments.iter().filter(|a| a.as_function_like().is_some()).cloned().collect();

        // Obsolete step for @OverloadResolutionByLambdaReturnType
        if !features.eager_lambda_analysis
            && completion_mode.is_until_first_lambda()
            && has_lambda_to_analyze(c, &function_like_list(&postponed_atoms_depending_on_function_type))
        {
            return;
        }

        if analyze_context_sensitive_resolution_alternatives(c, &postponed_arguments, &mut analyzer) {
            continue;
        }

        // Stage 1: analyze lambdas and callable references with fixed parameter types
        let ready = find_postponed_argument_with_fixed_input_types(c, &function_like_list(&postponed_atoms_depending_on_function_type))
            .map(|a| atom_ref_of(&postponed_atoms_depending_on_function_type, a));
        if let Some(atom) = ready {
            analyzer.analyze(c, &atom, false);
            continue;
        }

        let variable_for_fixation = find_first_variable_for_fixation_in_call(c, &*analyzer.analyzer, &postponed_arguments, completion_mode, top_level_type);
        let is_there_any_ready_for_fixation_variable = variable_for_fixation.is_some();

        // If there aren't any postponed arguments and ready for fixation variables, then completion isn't needed: nothing to do
        if postponed_arguments.is_empty() && !is_there_any_ready_for_fixation_variable {
            break;
        }

        // Atoms with revisable expected type (lambdas / callable references with a type variable
        // as expected type): their expected type may be revised to a more specific one (stage
        // 2) and the lambda atom replaced with a resolved one (stage 4).
        let postponed_arguments_with_revisable_type: Vec<AtomRef> =
            postponed_arguments.iter().filter(|a| a.as_revisable().is_some()).cloned().collect();
        let dependency_provider = TypeVariableDependencyInformationProvider::new(c, &marker_list(&postponed_arguments), Some(top_level_type));

        let first_state_for_static_receiver_atom =
            analyzer.analyzer.find_first_atom_with_expected_type_as_static_receiver_for_fixation(c, &postponed_arguments, &dependency_provider);

        if let Some((state, true)) = &first_state_for_static_receiver_atom {
            analyzer.analyzer.analyze_static_receiver_state(c, state.clone());
            continue;
        }

        // Stage 2: collect parameter types for postponed arguments
        let was_built_new_expected_type_for_some_argument = collect_parameter_types_and_build_new_expected_types(
            c,
            &revisable_list(&postponed_arguments_with_revisable_type),
            completion_mode,
            &dependency_provider,
            &top_level_type_variables,
        );
        if was_built_new_expected_type_for_some_argument {
            continue;
        }

        // Eventually, those steps will become unconditional
        if completion_mode.all_postponed_atoms_should_be_analyzed() || features.call_completion_refinements_for_25 {
            // Stage 3: fix variables for parameter types of all postponed arguments
            let markers = marker_list(&postponed_arguments);
            for argument in &postponed_atoms_depending_on_function_type {
                let function_like = argument.as_function_like().expect("function-like");
                let mode = if features.call_completion_refinements_for_25 { completion_mode } else { ConstraintSystemCompletionMode::Full };
                let next_variable = find_next_ready_variable_for_parameter_type(c, function_like, &markers, top_level_type, mode, &dependency_provider);
                if let Some(next_variable) = next_variable {
                    if fix_variable_if_ready(c, next_variable) {
                        continue 'completion;
                    }
                }
            }

            // Stage 4: create atoms with revised expected types if needed
            for argument in &postponed_arguments_with_revisable_type {
                if transform_to_atom_with_new_function_expected_type(c, &mut *analyzer.analyzer, argument) {
                    continue 'completion;
                }
            }
        }

        // Likely unnecessary or even a harmful step (TODO upstream: KT-86043)
        if completion_mode.all_postponed_atoms_should_be_analyzed() {
            // Stage 5: analyze the next ready postponed argument with revisable expected type
            let next = find_postponed_argument_with_revisable_expected_type(&marker_list(&postponed_arguments_with_revisable_type))
                .map(|a| atom_ref_of(&postponed_arguments_with_revisable_type, a));
            if let Some(atom) = next {
                analyzer.analyze(c, &atom, false);
                continue;
            }
        }

        // Stage 6: fix the next ready type variable with proper constraints
        if let Some(v) = variable_for_fixation {
            if fix_variable_if_ready(c, v) {
                continue;
            }
        }

        // Stage 7: try to complete call with the builder inference if there are uninferred type variables
        let are_there_appeared_proper_constraints_for_some_variable = try_to_complete_with_pcla(c, completion_mode, &postponed_arguments, &mut analyzer);
        if are_there_appeared_proper_constraints_for_some_variable {
            continue;
        }

        // Stage 8: analyze remaining CLs and CSR names using the bounds of their expected type variables
        if completion_mode.all_postponed_atoms_should_be_analyzed() {
            if let Some((state, _)) = first_state_for_static_receiver_atom {
                analyzer.analyzer.analyze_static_receiver_state(c, state);
                continue;
            }
        }

        if completion_mode.fix_not_inferred_type_variables_to_error_type() {
            // Stage 9: report "not enough information" for uninferred type variables
            report_not_enough_type_information(c, completion_mode, &*analyzer.analyzer, top_level_type, &postponed_arguments);
        }

        // Stage 10: force analysis of remaining not analyzed postponed arguments and rerun stages if there are
        if completion_mode.all_postponed_atoms_should_be_analyzed() {
            let remaining = find_remaining_not_analyzed_postponed_argument(&marker_list(&postponed_atoms_depending_on_function_type))
                .map(|a| atom_ref_of(&postponed_atoms_depending_on_function_type, a));
            if let Some(atom) = remaining {
                analyzer.analyze(c, &atom, false);
                continue;
            }
        }

        break;
    }
}

fn find_first_variable_for_fixation_in_call<H: CompletionHost>(
    c: &NewConstraintSystemImpl<'_>,
    host: &H,
    postponed_arguments: &[AtomRef],
    completion_mode: ConstraintSystemCompletionMode,
    top_level_type: TypeId,
) -> Option<VariableForFixation> {
    let all_type_variables = get_ordered_all_type_variables(c, host);
    find_first_variable_for_fixation(c, &all_type_variables, &marker_list(postponed_arguments), completion_mode, top_level_type)
}

/// PCLA (see `docs/fir/pcla.md` upstream): analyzes all eligible lambda arguments; returns
/// whether new proper constraints may have appeared.
fn try_to_complete_with_pcla<H: CompletionHost>(
    c: &mut NewConstraintSystemImpl<'_>,
    completion_mode: ConstraintSystemCompletionMode,
    postponed_arguments: &[AtomRef],
    analyzer: &mut AnalyzerWithLambdaTracker<'_, H>,
) -> bool {
    if !completion_mode.all_postponed_atoms_should_be_analyzed() {
        return false;
    }
    let lambda_arguments: Vec<AtomRef> = postponed_arguments.iter().filter(|a| a.cone_kind() == ConePostponedAtomKind::ResolvedLambda).cloned().collect();
    if lambda_arguments.is_empty() {
        return false;
    }
    let ctx = c.ctx();
    let mut any_analyzed = false;
    for argument in &lambda_arguments {
        let input_types = argument.as_function_like().expect("lambda is function-like").input_types();
        let not_fixed_input_type_variables = input_types
            .iter()
            .flat_map(|it| ctx.extract_type_variables(*it))
            .any(|it| !c.fixed_type_variables().contains_key(&it));
        if !not_fixed_input_type_variables {
            continue;
        }
        analyzer.analyze(c, argument, true);
        any_analyzed = true;
    }
    any_analyzed
}

fn transform_to_atom_with_new_function_expected_type<H: CompletionHost>(c: &mut NewConstraintSystemImpl<'_>, host: &mut H, argument: &AtomRef) -> bool {
    let ctx = c.ctx();
    let revisable = argument.as_revisable().expect("revisable");
    let Some(revised_expected_type) = revisable.revised_expected_type().filter(|t| ctx.is_some_function_type(*t)) else { return false };
    match argument.cone_kind() {
        ConePostponedAtomKind::ResolvedCallableReference => false,
        ConePostponedAtomKind::LambdaWithTypeVariableAsExpectedType => {
            host.transform_to_resolved_lambda(c, argument, revised_expected_type);
            true
        }
        k => panic!("Unsupported postponed argument type of {:?}", k),
    }
}

fn fix_variable_if_ready(c: &mut NewConstraintSystemImpl<'_>, variable_for_fixation: VariableForFixation) -> bool {
    assert!(c.not_fixed_type_variables().contains_key(&variable_for_fixation.variable));
    if !variable_for_fixation.is_ready() {
        return false;
    }
    fix_variable(c, variable_for_fixation.variable);
    true
}

fn analyze_context_sensitive_resolution_alternatives<H: CompletionHost>(
    c: &mut NewConstraintSystemImpl<'_>,
    postponed_arguments: &[AtomRef],
    analyzer: &mut AnalyzerWithLambdaTracker<'_, H>,
) -> bool {
    if !analyzer.analyzer.is_ide_mode() {
        return false;
    }
    let mut was_any = false;
    for atom in postponed_arguments {
        if atom.cone_kind() == ConePostponedAtomKind::ContextSensitiveAlternativeForQualifier {
            analyzer.analyzer.analyze_context_sensitive_alternative(c, atom);
            was_any = true;
        }
    }
    was_any
}

fn report_not_enough_type_information<H: CompletionHost>(
    c: &mut NewConstraintSystemImpl<'_>,
    completion_mode: ConstraintSystemCompletionMode,
    host: &H,
    top_level_type: TypeId,
    postponed_arguments: &[AtomRef],
) {
    while let Some(variable_for_fixation) = find_first_variable_for_fixation_in_call(c, host, postponed_arguments, completion_mode, top_level_type) {
        assert!(!variable_for_fixation.is_ready(), "At this stage there should be no remaining variables with proper constraints");
        process_variable_when_not_enough_information(c, variable_for_fixation.variable, host);
    }
}

fn process_variable_when_not_enough_information<H: CompletionHost>(c: &mut NewConstraintSystemImpl<'_>, type_variable: TypeVarId, host: &H) {
    let resolved_atom = host.find_statement_of_first_atom_with_variable(type_variable).or_else(|| host.first_top_level_atom_expression());
    if let Some(resolved_atom) = resolved_atom {
        let could = c.could_be_resolved_with_unrestricted_builder_inference();
        c.add_error(ConstraintSystemError::NotEnoughInformationForTypeParameter {
            type_variable,
            resolved_atom,
            could_be_resolved_with_unrestricted_builder_inference: could,
        });
    }
    let d = type_variable.data();
    let result_error_type = match d.kind {
        // ConeCannotInferTypeParameterType, isUninferredParameter = true
        TypeVarKind::TypeParameterBased => TypeId::error(ErrorKind::Uninferred(d.original_type_parameter)),
        // `createCannotInferErrorType(typeParameterSymbol = null)`: `ConeCannotInferValueParameterType`
        // without a parameter; reported on the lambda parameter that gets this type.
        TypeVarKind::LambdaParameterType => TypeId::error(ErrorKind::CannotInferValueParameterType { parameter: None, top_level_lambda: false }),
        _ => TypeId::error(ErrorKind::Other(format!("Cannot infer type variable {}", d.debug_name.as_str()).into())),
    };
    c.fix_variable(type_variable, result_error_type, ConstraintPosition::FixVariable { variable: type_variable });
}

/// `getOrderedAllTypeVariables(topLevelAtoms)`: distinct not fixed variables in call tree order.
fn get_ordered_all_type_variables<H: CompletionHost>(c: &NewConstraintSystemImpl<'_>, host: &H) -> Vec<TypeVarId> {
    let not_fixed = c.not_fixed_type_variables();
    let mut result: Vec<TypeVarId> = Vec::with_capacity(not_fixed.len());
    for v in host.ordered_type_variables() {
        if not_fixed.contains_key(&v) && !result.contains(&v) {
            result.push(v);
        }
    }
    result
}

/// `ConstraintSystemCompleter.fixVariable(c, variableWithConstraints)`.
pub fn fix_variable(c: &mut NewConstraintSystemImpl<'_>, variable: TypeVarId) {
    let result_type = find_result_type(c, variable, ResolveDirection::Unknown);
    c.fix_variable(variable, result_type, ConstraintPosition::FixVariable { variable });
}
