//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/FirExhaustiveWhenChecker.kt and the `WHEN_MISSING_CASES` renderer of
//! FirDiagnosticRenderers.kt / `WhenMissingCase.toString` from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, ExhaustivenessStatus, ExprKind, Modality, WhenMissingCase};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::status_flags;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::class_symbol;

/// `FirExhaustiveWhenChecker`.
pub fn exhaustive_when_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::When { branches, used_as_expression, exhaustiveness, .. } = &e.expr.kind else { return };
    let source_kind = (!e.expr.source.node.is_none()).then(|| ctx.tree.kind(NodeId(e.expr.source.node.0)));
    let is_if = source_kind == Some(SyntaxKind::IF);
    // `reportNotExhaustive`.
    match exhaustiveness.as_deref() {
        None => {}
        Some(ExhaustivenessStatus::NotExhaustive { reasons, subject_type }) => {
            if !e.expr.source.node.is_none() {
                let subject_class = subject_type.and_then(|t| class_symbol(ctx, t));
                if *used_as_expression {
                    if is_if {
                        reporter.report(e.expr.source, "INVALID_IF_AS_EXPRESSION", vec![]);
                    } else if source_kind == Some(SyntaxKind::WHEN) {
                        report_no_else_in_when(ctx, e, reasons, subject_class, reporter);
                    }
                } else if let Some(c) = subject_class {
                    let status = ctx.r.class_status(c);
                    let is_boolean = subject_type.and_then(|t| t.class_id()) == Some(standard_class_ids().boolean);
                    if status.modality == Modality::Sealed || ctx.r.class_kind(c) == Some(ClassKind::EnumClass) || is_boolean {
                        report_no_else_in_when(ctx, e, reasons, Some(c), reporter);
                    }
                }
            }
        }
        Some(_) => {
            // `reportEmptyThenInExpression`.
            if is_if && *used_as_expression {
                let empty_then = match branches.first() {
                    None => true,
                    Some(b) => {
                        let r = e.at(b.result);
                        r.expr.source.node.is_none() && matches!(&r.expr.kind, ExprKind::Block { statements } if statements.is_empty())
                    }
                };
                if empty_then {
                    reporter.report(e.expr.source, "INVALID_IF_AS_EXPRESSION", vec![]);
                }
            }
        }
    }
    // `reportElseMisplaced`.
    let n = branches.len();
    for (i, b) in branches.iter().enumerate() {
        if matches!(e.at(b.condition).expr.kind, ExprKind::ElseIfTrue) && i + 1 < n {
            reporter.report(b.source, "ELSE_MISPLACED_IN_WHEN", vec![]);
        }
    }
    // `reportRedundantElse`.
    if matches!(exhaustiveness.as_deref(), Some(ExhaustivenessStatus::RedundantlyExhaustive)) {
        for b in branches {
            if !b.source.node.is_none() && matches!(e.at(b.condition).expr.kind, ExprKind::ElseIfTrue) {
                reporter.report(b.source, "REDUNDANT_ELSE_IN_WHEN", vec![]);
            }
        }
    }
}

fn report_no_else_in_when(
    ctx: &CheckerContext<'_>,
    e: &ExprNode<'_>,
    missing: &[WhenMissingCase],
    subject_class: Option<ktrs_sema::symbols::ClassSymbol>,
    reporter: &mut Reporter<'_>,
) {
    let description = match subject_class {
        Some(c) if ctx.r.class_status(c).has(status_flags::EXPECT) => {
            let kind = if ctx.r.class_kind(c) == Some(ClassKind::EnumClass) { "enum" } else { "sealed" };
            format!(" ('when' with expect {kind} subject cannot be exhaustive without else branch)")
        }
        _ => String::new(),
    };
    reporter.report(e.expr.source, "NO_ELSE_IN_WHEN", vec![render_missing_cases(missing), description]);
}

/// `WhenMissingCase.toString()`.
fn missing_case(c: &WhenMissingCase) -> String {
    match c {
        WhenMissingCase::Unknown => "unknown".into(),
        WhenMissingCase::NullIsMissing => "null".into(),
        WhenMissingCase::BooleanIsMissing(v) => v.to_string(),
        WhenMissingCase::IsTypeCheckIsMissing { class_id, is_singleton, num_type_args } => {
            let args = if *num_type_args == 0 { String::new() } else { format!("<{}>", vec!["*"; *num_type_args as usize].join(", ")) };
            let ty = format!("{}{args}", class_id.short_name().as_str());
            if *is_singleton {
                ty
            } else {
                format!("is {ty}")
            }
        }
        WhenMissingCase::EnumCheckIsMissing(id) => id.name.as_str().to_string(),
    }
}

/// `WHEN_MISSING_CASES`.
pub fn render_missing_cases(cases: &[WhenMissingCase]) -> String {
    if cases.len() == 1 && cases[0] == WhenMissingCase::Unknown {
        return "an 'else' branch".into();
    }
    const LIMIT: usize = 7;
    let mut parts: Vec<String> = cases.iter().take(LIMIT).map(|c| format!("'{}'", missing_case(c))).collect();
    if cases.len() > LIMIT {
        parts.push("...".into());
    }
    let branches = if cases.len() > 1 { "branches" } else { "branch" };
    format!("the {} {branches} or an 'else' branch", parts.join(", "))
}
