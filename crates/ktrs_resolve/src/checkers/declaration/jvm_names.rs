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

/// `packageFqName.pathSegments()`: the names as written (`FqName.child` keeps a quoted name with
/// a dot as one segment, while lookups compare the dotted string, which the HIR package splits).
pub fn file_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_syntax::ast::KtFile;
    let t = ctx.tree;
    let Some(directive) = KtFile::root(t).and_then(|f| f.package_directive(t)) else { return };
    for name in directive.package_names(t) {
        check_name(Name::identifier(name.referenced_name(t)), ctx.file.package_source, reporter);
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
