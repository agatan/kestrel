//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {syntax/FirUnsupportedDefaultValueInFunctionTypeParameterChecker,
//! syntax/FirUnsupportedModifiersInFunctionTypeParameterChecker,
//! type/FirDuplicateParameterNameInFunctionTypeChecker}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; the syntax checkers read the CST. The duplicate names are those
//! written in the function type ref, as names or `@ParameterName` (upstream reads the parameter
//! name attributes of the resolved type).

use ktrs_sema::hir::{Source, Src, TypeRefKind};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};

/// The three checkers of a function type ref.
pub fn function_type_parameters_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let TypeRefKind::Function { parameters, .. } = &t.type_ref.kind else { return };
    let tree = ctx.tree;
    let source_of = |n: NodeId| Source::real(Src(n.0));
    for parameter in parameters.iter() {
        if parameter.source.node.is_none() || !parameter.source.is_real() {
            continue;
        }
        let node = NodeId(parameter.source.node.0);
        if tree.kind(node) != K::VALUE_PARAMETER {
            continue;
        }
        // `defaultValueForParameter`: the expression after `=`.
        let mut after_eq = false;
        for child in tree.children(node) {
            let kind = tree.kind(child);
            if kind == K::EQ {
                after_eq = true;
            } else if after_eq && !kind.is_trivia() {
                reporter.report(source_of(child), "UNSUPPORTED", vec!["Function type parameters cannot have default values.".into()]);
                break;
            }
        }
        if let Some(list) = tree.first_child_of_kind(node, K::MODIFIER_LIST) {
            let children: Vec<NodeId> = tree.children(list).filter(|c| !tree.kind(*c).is_trivia()).collect();
            for &child in children.iter().filter(|c| !matches!(tree.kind(**c), K::ANNOTATION_ENTRY | K::ANNOTATION)) {
                reporter.report(source_of(child), "UNSUPPORTED", vec!["Function type parameters cannot have modifiers.".into()]);
            }
            for &child in children.iter().filter(|c| tree.kind(**c) == K::ANNOTATION_ENTRY) {
                reporter.report(source_of(child), "UNSUPPORTED", vec!["Function type parameters cannot have annotations.".into()]);
            }
        }
        if let Some(keyword) = tree.children(node).find(|c| matches!(tree.kind(*c), K::VAL_KEYWORD | K::VAR_KEYWORD)) {
            reporter.report(source_of(keyword), "UNSUPPORTED", vec!["Function type parameters cannot be 'val' or 'var'.".into()]);
        }
    }
    // `FirDuplicateParameterNameInFunctionTypeChecker`: once per name used twice or more.
    let mut seen: Vec<(ktrs_sema::name::Name, usize)> = Vec::new();
    // `valueParameterName`: the written name, else that of the first `@ParameterName` of the
    // parameter's type (read from the annotation's source text).
    let annotated_name = |type_ref: ktrs_sema::hir::TypeRefId| -> Option<ktrs_sema::name::Name> {
        t.arena.type_ref(type_ref).annotations.iter().find_map(|&a| {
            let class = crate::checkers::declaration::annotation_target::annotation_class(ctx, t.arena, a)?.class_id()?;
            if class.as_string() != "kotlin/ParameterName" {
                return None;
            }
            let source = t.arena.expr(a).source;
            if source.node.is_none() {
                return None;
            }
            let text = tree.node_text(NodeId(source.node.0));
            let start = text.find('"')? + 1;
            let end = start + text[start..].find('"')?;
            Some(ktrs_sema::name::Name::new(&text[start..end]))
        })
    };
    for name in parameters.iter().filter_map(|p| p.name.or_else(|| annotated_name(p.type_ref))) {
        match seen.iter_mut().find(|(n, _)| *n == name) {
            Some(entry) => entry.1 += 1,
            None => seen.push((name, 1)),
        }
    }
    for _ in seen.iter().filter(|(_, count)| *count >= 2) {
        reporter.report(t.type_ref.source, "DUPLICATE_PARAMETER_NAME_IN_FUNCTION_TYPE", vec![]);
    }
}
