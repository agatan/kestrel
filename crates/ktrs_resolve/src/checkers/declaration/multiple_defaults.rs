//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirMultipleDefaultsInheritedFromSupertypesChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; names of the class scope are visited in name order. Default
//! values of `actual` functions (taken from their `expect` upstream) are not looked up.

use ktrs_sema::hir::{DeclKind, Source};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, Origin};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::source_in_arena;
use crate::checkers::symbol_renderer as sr;
use crate::member_scopes::{self, containing_class_lookup_tag, unwrap_substitution_overrides, OverriddenKind, ProcessorAction, ScopeRef};

/// `FirMultipleDefaultsInheritedFromSupertypesChecker.Regular` / `.ForExpectClass`.
pub fn multiple_defaults_inherited_from_supertypes_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(_) | DeclKind::AnonymousObject(_)) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    if ctx.r.class_status(class).has(sf::EXTERNAL) {
        return;
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    for name in names {
        member_scopes::prewarm(scope, OverriddenKind::Function, name);
        let mut functions = Vec::new();
        scope.process_functions_by_name(name, &mut |f| functions.push(f));
        for f in functions {
            let original = unwrap_substitution_overrides(f);
            if original.kind() != CallableKind::Function || containing_class_lookup_tag(original) != Some(class.class_id()) {
                continue;
            }
            check_function(ctx, d, class, original, scope, reporter);
        }
    }
}

/// `checkFunction`.
fn check_function(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class: ClassSymbol, function: CallableSymbol, scope: ScopeRef, reporter: &mut Reporter<'_>) {
    let has_default = |f: CallableSymbol, index: usize| f.data().signature.get().is_some_and(|s| s.value_parameters.get(index).is_some_and(|p| p.has_default));
    let mut overridden: Vec<CallableSymbol> = Vec::new();
    member_scopes::process_all_overridden(scope, OverriddenKind::Function, function, &mut |o| {
        if o.data().signature.get().is_some_and(|s| s.value_parameters.iter().any(|p| p.has_default)) && !overridden.contains(&o) {
            overridden.push(o);
        }
        ProcessorAction::Next
    });
    if overridden.len() <= 1 {
        return;
    }
    let is_explicit_override = matches!(function.data().origin, Origin::Source { .. } | Origin::Local { .. })
        && !member_scopes::is_intersection_override(function)
        && !member_scopes::is_substitution_override(function)
        && !member_scopes::is_delegated(function);
    let immediate_supertypes: Vec<_> = class.data().supertypes.get().map(|s| s.iter().filter_map(|t| t.class_id()).collect()).unwrap_or_default();
    let k1_would_consider: Vec<CallableSymbol> = overridden.iter().copied().filter(|o| containing_class_lookup_tag(*o).is_some_and(|c| immediate_supertypes.contains(&c))).collect();
    let Some(signature) = function.data().signature.get() else { return };
    for (index, parameter) in signature.value_parameters.iter().enumerate() {
        let bases: Vec<CallableSymbol> = overridden.iter().copied().filter(|o| has_default(*o, index)).collect();
        if bases.len() <= 1 {
            continue;
        }
        let k1_would_miss = k1_would_consider.iter().filter(|o| has_default(**o, index)).count() <= 1;
        // `CALLABLES_FQ_NAMES`.
        let rendered: Vec<String> = bases
            .iter()
            .map(|b| {
                let origin = containing_class_lookup_tag(*b).map(|c| format!(", defined in {}", c.as_fq_name().as_string())).unwrap_or_default();
                format!("    {}{origin}", sr::callable(ctx.r, ctx.session, *b))
            })
            .collect();
        let args = vec![function.data().id.name.to_string(), sr::value_parameter(ctx.r, ctx.session, parameter), format!("\n{}\n", rendered.join("\n"))];
        let report = |reporter: &mut Reporter<'_>, source: Source, base: &'static str, args: Vec<String>| {
            if k1_would_miss {
                let deprecation: &'static str = match base {
                    "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES" => "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_DEPRECATION",
                    _ => "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE_DEPRECATION",
                };
                reporter.report_deprecation(source, deprecation, args, ctx.language());
            } else {
                reporter.report(source, base, args);
            }
        };
        if !is_explicit_override {
            report(reporter, d.decl.source, "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES_WHEN_NO_EXPLICIT_OVERRIDE", args);
            // Avoid duplicates.
            break;
        }
        let Some(source) = parameter.symbol.and_then(|p| source_in_arena(ctx, d.arena, p.data().origin)) else { continue };
        report(reporter, source, "MULTIPLE_DEFAULTS_INHERITED_FROM_SUPERTYPES", args);
    }
}
