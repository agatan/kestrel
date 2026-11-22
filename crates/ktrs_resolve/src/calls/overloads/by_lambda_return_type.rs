//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/overloads/
//! FirOverloadByLambdaReturnTypeResolver.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! `@OverloadResolutionByLambdaReturnType`: when several candidates take the same lambda, the
//! lambda is analyzed once (with the first candidate) and its return arguments are checked
//! against every candidate. Inside a PCLA lambda the input types of the lambda are semi-fixed
//! first (`T` of `Iterable<T>.flatMap` to the builder's type variable), so that the candidates
//! agree on them.

use std::rc::Rc;

use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::typesystem::substitution::ConeSubstitutor;
use ktrs_sema::typesystem::LanguageFeature;

use crate::inference::completion::ConstraintSystemCompletionMode;

use super::super::atoms::PostponedAtom;
use super::super::candidate::{CandidateRef, ResolutionDiagnostic};
use super::super::completion;
use super::super::symbol_utils as su;
use super::super::ResolutionHost;

fn annotation_class_id() -> ClassId {
    ClassId::top_level(FqName::parse("kotlin"), Name::identifier("OverloadResolutionByLambdaReturnType"))
}

fn has_annotation(c: &CandidateRef) -> bool {
    c.symbol().callable().is_some_and(|s| su::has_annotation(s, annotation_class_id()))
}

/// `FirOverloadByLambdaReturnTypeResolver.reduceCandidates(call, allCandidates, bestCandidates)`.
pub fn reduce_candidates(host: &mut dyn ResolutionHost, all_candidates: &[CandidateRef], best: Vec<CandidateRef>) -> Vec<CandidateRef> {
    if best.len() <= 1 || host.session().supports(LanguageFeature::EagerLambdaAnalysis) {
        return best;
    }
    let with_annotation: Vec<CandidateRef> = all_candidates.iter().filter(|c| has_annotation(c)).cloned().collect();
    if with_annotation.is_empty() {
        return best;
    }
    let contains = |set: &[CandidateRef], c: &CandidateRef| set.iter().any(|x| Rc::ptr_eq(x, c));
    let without_annotation: Vec<CandidateRef> = best.iter().filter(|c| !contains(&with_annotation, c)).cloned().collect();
    let Some(new_candidates) = analyze_lambda_and_reduce(host, &best) else { return best };
    let mut maximally_specific = super::choose_maximally_specific_candidates(&*host, new_candidates);
    if maximally_specific.len() > 1 && without_annotation.iter().any(|c| contains(&maximally_specific, c)) {
        maximally_specific.retain(|c| !contains(&with_annotation, c));
        if let [single] = maximally_specific.as_slice() {
            single.add_diagnostic(ResolutionDiagnostic::CandidateChosenUsingOverloadResolutionByLambdaAnnotation);
        }
    }
    maximally_specific
}

/// `analyzeLambdaAndReduceNumberOfCandidatesRegardingOverloadResolutionByLambdaReturnType`.
fn analyze_lambda_and_reduce(host: &mut dyn ResolutionHost, candidates: &[CandidateRef]) -> Option<Vec<CandidateRef>> {
    if candidates.iter().any(|c| !c.is_successful()) {
        return Some(candidates.to_vec());
    }
    // (candidate, lambda) for the single not analyzed lambda shared by all candidates.
    let mut lambdas: Vec<(CandidateRef, Rc<PostponedAtom>)> = Vec::new();
    let mut lambda_expr = None;
    for c in candidates {
        for a in c.postponed_atoms.borrow().iter() {
            let Some(l) = a.as_lambda() else { continue };
            if a.analyzed.get() {
                continue;
            }
            match lambda_expr {
                None => lambda_expr = Some(l.anonymous_function.expr),
                Some(e) if e != l.anonymous_function.expr => return None,
                Some(_) => {}
            }
            lambdas.push((c.clone(), a.clone()));
        }
    }
    if lambdas.is_empty() {
        return None;
    }
    let ctx = host.session().ctx;
    let first_count = lambdas[0].1.as_lambda().expect("lambda").parameter_types.len();
    if !lambdas.iter().all(|(_, a)| a.as_lambda().expect("lambda").parameter_types.len() == first_count) {
        return None;
    }
    if !lambdas.iter().all(|(_, a)| a.expected_type_of().is_some_and(|t| ctx.is_some_function_type(t))) {
        return None;
    }
    let inference_session = host.inference_session().and_then(|s| s.as_pcla().cloned());
    for (candidate, atom) in &lambdas {
        let initial = completion::initial_type_of_candidate(&*host, candidate);
        completion::run_completion_for_call(host, candidate, ConstraintSystemCompletionMode::UntilFirstLambda, initial);
        if let Some(session) = &inference_session {
            for input_type in atom.as_lambda().expect("lambda").input_types() {
                session.semi_fix_type_variables_allowing_fixation_to_other_ones(input_type, &mut candidate.system());
            }
        }
    }
    let semi_fixed = inference_session.as_ref().map(|s| s.semi_fixed()).unwrap_or_default();
    let input_types: Vec<Vec<ktrs_sema::types::TypeId>> = lambdas
        .iter()
        .map(|(c, a)| {
            let s = c.system_ref().build_current_substitutor_with(&semi_fixed);
            a.as_lambda().expect("lambda").input_types().iter().map(|t| s.substitute_or_self(ctx, *t)).collect()
        })
        .collect();
    if !input_types.iter().all(|t| *t == input_types[0]) {
        return None;
    }
    for (candidate, atom) in &lambdas {
        completion::prepare_lambda_atom_for_factory_pattern(&*host, atom, candidate);
    }
    let (first_candidate, first_atom) = lambdas[0].clone();
    // PCLA is not used for this lambda (the case did not work in K1 either).
    let mode = completion::LambdaAnalysisMode::OverloadByLambdaReturnType { allow_fixation_to_other_type_variables: !semi_fixed.is_empty() };
    let results = completion::analyze_lambda_with(host, &first_candidate, &first_atom, mode);
    for (candidate, atom) in &lambdas[1..] {
        let fresh: Vec<_> = results.return_atoms.iter().map(|a| a.make_fresh_copy()).collect();
        completion::apply_results_of_analyzed_lambda_to_candidate_system(host, candidate, atom, &fresh, &results, &semi_fixed);
    }
    let successful: Vec<CandidateRef> = candidates.iter().filter(|c| c.is_successful()).cloned().collect();
    Some(if successful.is_empty() { candidates.to_vec() } else { successful })
}
