//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirFunInterfaceDeclarationChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. Names of the unsubstituted scope are visited in name order.

use ktrs_sema::hir::{ClassKind, DeclKind, Modality};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::source_in_file;
use crate::member_scopes;

/// `FirFunInterfaceDeclarationChecker.Regular` / `.ForExpectClass`.
pub fn fun_interface_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    if k.class_kind != ClassKind::Interface || !ctx.r.class_status(class).has(sf::FUN_INTERFACE) {
        return;
    }
    // Local interfaces are an error of their own (LOCAL_INTERFACE_NOT_ALLOWED), and the member
    // scope of a local class does not see its members here: report nothing, like kotlinc for
    // a local fun interface whose single abstract function it finds.
    if k.is_local {
        return;
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    let source = d.decl.source;
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    let mut abstract_function: Option<CallableSymbol> = None;
    let is_abstract = |s: CallableSymbol| member_scopes::status(s).modality == Modality::Abstract;
    let in_class = |s: CallableSymbol| member_scopes::containing_class_lookup_tag(s) == Some(class.class_id());
    for name in names {
        scope.process_functions_by_name(name, &mut |f| {
            if f.kind() == CallableKind::Function && is_abstract(f) {
                if abstract_function.is_none() {
                    abstract_function = Some(f);
                } else {
                    reporter.report(source, "FUN_INTERFACE_WRONG_COUNT_OF_ABSTRACT_MEMBERS", vec![]);
                }
            }
        });
        scope.process_properties_by_name(name, &mut |p| {
            if p.kind() != CallableKind::Property || !is_abstract(p) {
                return;
            }
            let at = if in_class(p) { source_in_file(ctx, p.data().origin) } else { Some(source) };
            if let Some(at) = at {
                reporter.report(at, "FUN_INTERFACE_CANNOT_HAVE_ABSTRACT_PROPERTIES", vec![]);
            }
        });
    }
    let Some(function) = abstract_function else {
        reporter.report(source, "FUN_INTERFACE_WRONG_COUNT_OF_ABSTRACT_MEMBERS", vec![]);
        return;
    };
    let in_fun_interface = in_class(function);
    let own_source = |s: Option<CallableSymbol>| if in_fun_interface { s.and_then(|s| source_in_file(ctx, s.data().origin)) } else { Some(source) };
    if !function.data().type_parameters.is_empty() {
        if let Some(at) = own_source(Some(function)) {
            reporter.report(at, "FUN_INTERFACE_ABSTRACT_METHOD_WITH_TYPE_PARAMETERS", vec![]);
        }
    }
    let Some(signature) = function.data().signature.get() else { return };
    for p in &signature.value_parameters {
        if p.has_default {
            if let Some(at) = own_source(p.symbol) {
                reporter.report(at, "FUN_INTERFACE_ABSTRACT_METHOD_WITH_DEFAULT_VALUE", vec![]);
            }
        }
    }
}
