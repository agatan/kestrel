//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/FirAccidentalOverrideClashChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use ktrs_sema::hir::Modality;
use ktrs_sema::symbols::status_flags as sf;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::symbol_renderer::symbol_with_containing_declaration;
use crate::java::jvm_signatures::{compute_jvm_descriptor, is_same_as_builtin_method_with_erased_value_parameters, is_same_as_renamed_in_jvm_builtin};
use crate::java::special::{initial_signature, is_hidden_to_overcome_signature_clash};
use crate::member_scopes;

/// `FirAccidentalOverrideClashChecker`: an override that has the JVM descriptor of a hidden copy
/// of a Java method (a renamed built-in such as `charAt` for `get`, or one with erased
/// parameters) overrides both on the JVM.
pub fn accidental_override_clash_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(function) = d.callable() else { return };
    let name = function.data().id.name;
    let may_be_renamed_built_in = is_same_as_renamed_in_jvm_builtin(name);
    if !may_be_renamed_built_in && !is_same_as_builtin_method_with_erased_value_parameters(name) {
        return;
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    if !member_scopes::status(function).has(sf::OVERRIDE) {
        return;
    }
    let Some(Sym::Class(class)) = ctx.containing_class().and_then(|c| c.symbol) else { return };
    let ss = phase.scope_session(ctx.session);
    let scope = ss.unsubstituted_scope(class);
    let descriptor = compute_jvm_descriptor(ss.env, function);
    let mut clash = None;
    scope.process_functions_by_name(name, &mut |hidden| {
        if clash.is_some() || !is_hidden_to_overcome_signature_clash(hidden) || member_scopes::status(hidden).modality == Modality::Final {
            return;
        }
        if compute_jvm_descriptor(ss.env, hidden) != descriptor {
            return;
        }
        if let Some(regular_base) = initial_signature(hidden) {
            clash = Some((hidden, regular_base));
        }
    });
    let Some((hidden, regular_base)) = clash else { return };
    let description = if may_be_renamed_built_in { "a renamed function" } else { "a function with erased parameters" };
    reporter.report(
        d.decl.source,
        "ACCIDENTAL_OVERRIDE_CLASH_BY_JVM_SIGNATURE",
        vec![
            symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(hidden)),
            description.to_owned(),
            symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(regular_base)),
        ],
    );
}
