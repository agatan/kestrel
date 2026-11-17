//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirJavaAnnotationsChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.

use ktrs_sema::hir::{ArgumentKind, ExprKind, SrcKind};
use ktrs_sema::symbols::Origin;

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter};
use crate::checkers::declaration::annotation_target::annotation_class;

/// `javaToKotlinNameMap`.
fn kotlin_replacement(java: &str) -> Option<&'static str> {
    Some(match java {
        "java/lang/annotation/Target" => "kotlin.annotation.Target",
        "java/lang/annotation/Retention" => "kotlin.annotation.Retention",
        "java/lang/Deprecated" => "kotlin.Deprecated",
        "java/lang/annotation/Documented" => "kotlin.annotation.MustBeDocumented",
        _ => return None,
    })
}

/// `FirJavaAnnotationsChecker`.
pub fn java_annotations_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::AnnotationCall { arguments, arguments_body, .. } = &e.expr.kind else { return };
    if ctx.containing_declarations.last().is_none_or(|c| c.decl.source.kind != SrcKind::Real) {
        return;
    }
    let Some(t) = annotation_class(ctx, e.arena, e.id) else { return };
    // `abbreviatedTypeOrSelf`: an annotation used through a type alias is not the Java one.
    let t = t.attrs().abbreviation.unwrap_or(t);
    let Some(class_id) = t.class_id() else { return };
    let Some(class) = ctx.r.class_like(ctx.session, class_id) else { return };
    if !matches!(class.data().origin, Origin::Java { .. } | Origin::JavaSource { .. }) {
        return;
    }
    if let Some(better) = kotlin_replacement(&class_id.as_string()) {
        reporter.report(e.expr.source, "DEPRECATED_JAVA_ANNOTATION", vec![better.to_string()]);
    }
    // `argumentList.mapping` of a Java source annotation: positional arguments map to the
    // constructor parameters not named elsewhere, in order (`value` first); a vararg parameter
    // takes all of them. The parameters of binary Java annotations take named arguments only
    // (a positional one is TOO_MANY_ARGUMENTS), so nothing is reported for them.
    if !matches!(class.data().origin, Origin::JavaSource { .. }) {
        return;
    }
    let Some(members) = class.data().members.get() else { return };
    let Some(signature) = members.constructors.first().and_then(|c| c.data().signature.get()) else { return };
    let args = match e.arena {
        Arena::Body(b, a) if b == *arguments_body => a,
        _ => match ctx.bodies.resolved(*arguments_body) {
            // Raw annotation arguments are not kept without resolved bodies.
            Some((a, _)) => a,
            None => return,
        },
    };
    let named: Vec<&str> = arguments
        .iter()
        .filter_map(|a| match &a.kind {
            ArgumentKind::Named(n) | ArgumentKind::NamedSpread(n) => Some(n.as_str()),
            _ => None,
        })
        .collect();
    let mut index = 0;
    for a in arguments {
        if !matches!(a.kind, ArgumentKind::Positional | ArgumentKind::Spread) {
            continue;
        }
        while signature.value_parameters.get(index).is_some_and(|p| named.contains(&p.name.as_str())) {
            index += 1;
        }
        let Some(parameter) = signature.value_parameters.get(index) else { break };
        if parameter.vararg_element.is_none() {
            index += 1;
        }
        if a.kind != ArgumentKind::Positional || matches!(args.exprs.get(a.expr.idx()).map(|x| &x.kind), Some(ExprKind::Error { .. }) | None) {
            continue;
        }
        if parameter.name.as_str() != "value" {
            reporter.report(args.expr(a.expr).source, "POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION", vec![]);
        }
    }
}
