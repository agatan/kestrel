//! Port of FirJvmNamesChecker, FirJvmInvalidAndDangerousCharactersChecker and
//! FirFunctionalTypeParameterNameChecker (Kotlin project, Copyright 2010-2026
//! JetBrains s.r.o. and contributors, Apache License 2.0). Modified: Rust over HIR.
use ktrs_sema::hir::{DeclKind, Source, TypeRefKind};
use ktrs_sema::name::Name;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, TypeRefNode};

fn check_name(name: Name, source: Source, reporter: &mut Reporter<'_>) {
    if !source.is_real() || source.node.is_none() {
        return;
    }
    let text = name.as_str();
    // FIR intersects ordered sets, so each character appears once in this order.
    let illegal: String = ['.', ';', '[', ']', '/', '<', '>', ':', '\\']
        .into_iter()
        .filter(|c| text.contains(*c))
        .collect();
    if !illegal.is_empty() {
        reporter.report(
            source,
            "INVALID_CHARACTERS",
            vec![format!("contains illegal characters: {illegal}")],
        );
    } else {
        let dangerous: String = ['?', '*', '"', '|', '%']
            .into_iter()
            .filter(|c| text.contains(*c))
            .collect();
        if !dangerous.is_empty() {
            reporter.report(source, "DANGEROUS_CHARACTERS", vec![dangerous]);
        }
    }
}

pub fn declaration_checker(
    ctx: &CheckerContext<'_>,
    d: &DeclNode<'_>,
    reporter: &mut Reporter<'_>,
) {
    if matches!(
        d.decl.kind,
        DeclKind::Class(_)
            | DeclKind::Function(_)
            | DeclKind::Property(_)
            | DeclKind::TypeParameter(_)
            | DeclKind::EnumEntry { .. }
            | DeclKind::TypeAlias { .. }
            | DeclKind::ValueParameter(_)
    ) {
        // HIR's Name::is_special uses a leading '<', which also matches escaped
        // identifiers such as `<entry`. FIR keeps identifier/special names distinct.
        if d.decl.name.is_special() {
            let source = d.decl.source.node;
            if source.is_none()
                || !ctx.tree.children(ktrs_syntax::NodeId(source.0)).any(|id| {
                    ctx.tree.kind(id) == ktrs_syntax::kind::SyntaxKind::IDENTIFIER
                        && Name::identifier(ctx.tree.node_text(id)) == d.decl.name
                })
            {
                return;
            }
        }
        check_name(d.decl.name, d.decl.source, reporter);
    }
}

pub fn file_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    for name in ctx.file.package.segments() {
        check_name(name, ctx.file.package_source, reporter);
    }
}

pub fn functional_type_parameter_checker(
    _ctx: &CheckerContext<'_>,
    t: &TypeRefNode<'_>,
    reporter: &mut Reporter<'_>,
) {
    if let TypeRefKind::Function { parameters, .. } = &t.type_ref.kind {
        for parameter in parameters {
            if let Some(name) = parameter.name {
                check_name(name, parameter.source, reporter);
            }
        }
    }
}
