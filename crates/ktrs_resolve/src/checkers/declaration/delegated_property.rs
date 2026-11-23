//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirDelegatedPropertyChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The kind of a `getValue` / `setValue` call error is recorded when the call
//! diagnostic is created (`body::cone::DelegateCallError`); `ConeConstraintSystemHasContradiction`
//! of an unsuccessful candidate is not distinguished (its diagnostics stay on the call), and
//! RECURSION_IN_IMPLICIT_TYPES on the delegate is not reported here.

use ktrs_sema::hir::{DeclKind, ExprKind, Reference};

use crate::body::cone::{is_delegated_property_accessor, ConeDiagnostic, DelegateCallError};
use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::helpers::is_subtype_of;
use crate::checkers::renderers::{render_type, render_types, TypeRenderer};

/// `FirDelegatedPropertyChecker`.
pub fn delegated_property_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let Some(delegate) = p.delegate.and_then(|c| code_root(ctx, d.arena, c)) else { return };
    let Some(delegate_type) = delegate.ty() else { return };
    if delegate_type.is_error() {
        return;
    }
    let source = delegate.expr.source;
    let Some(property_type) = d.callable().and_then(|c| c.data().return_type.get().copied()) else { return };
    for (accessor, is_get) in [(p.getter, true), (p.setter, false)] {
        let Some(accessor) = accessor else { continue };
        let DeclKind::PropertyAccessor(a) = &d.arena.decl(accessor).kind else { continue };
        let Some(root) = a.body.and_then(|c| code_root(ctx, d.arena, c)) else { continue };
        let Arena::Body(body_id, body) = root.arena else { continue };
        // `DelegatedPropertyAccessorVisitor`: `visitFunctionCall` does not visit the call's children.
        let mut calls = Vec::new();
        let mut stack = vec![root.id];
        while let Some(e) = stack.pop() {
            let kind = &body.expr(e).kind;
            if matches!(kind, ExprKind::Call { .. }) {
                calls.push(e);
            } else {
                crate::body::model::for_each_child(kind, &mut |c| stack.push(c));
            }
        }
        for e in calls {
            let call = ExprNode::new(root.arena, e);
            let ExprKind::Call { callee, arguments, .. } = &call.expr.kind else { continue };
            let error = match callee {
                Reference::ConeError { diagnostic, source, .. } | Reference::WithCandidate { error: Some(diagnostic), source, .. } => Some((*diagnostic, *source)),
                Reference::ResolvedError(r) => Some((r.diagnostic, r.source)),
                _ => None,
            };
            let delegate_error = error.filter(|(_, s)| is_delegated_property_accessor(*s)).and_then(|(id, _)| match ctx.bodies.cone(body_id, id) {
                Some(ConeDiagnostic::Call(c)) => c.delegate.clone(),
                _ => None,
            });
            match delegate_error {
                Some(error) => {
                    let renderer = TypeRenderer::short();
                    let arguments: Vec<String> = arguments.iter().map(|a| ExprNode::new(root.arena, a.expr).ty().map_or_else(|| "???".to_string(), |t| renderer.render(t))).collect();
                    let signature = format!("{}({})", if is_get { "getValue" } else { "setValue" }, arguments.join(", "));
                    match error {
                        DelegateCallError::Missing => {
                            let description = if is_get { "delegate" } else { "delegate for var (read-write property)" };
                            reporter.report(source, "DELEGATE_SPECIAL_FUNCTION_MISSING", vec![signature, render_type(delegate_type), description.into()]);
                        }
                        DelegateCallError::Ambiguity(candidates) => reporter.report(source, "DELEGATE_SPECIAL_FUNCTION_AMBIGUITY", vec![signature, candidates]),
                        DelegateCallError::NoneApplicable(candidates) => reporter.report(source, "DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE", vec![signature, candidates]),
                    }
                }
                // A `getValue` property with an `invoke` (NOT_FUNCTION_AS_OPERATOR, FirConventionFunctionCallChecker)
                // is a call of the property in ktrs, typed by the property, not by `invoke`.
                None if is_get && !resolves_to_variable(callee) => {
                    let Some(return_type) = call.ty() else { continue };
                    if !is_subtype_of(ctx, return_type, property_type) {
                        let [expected, actual] = render_types([property_type, return_type]);
                        reporter.report(source, "DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH", vec!["getValue".into(), expected, actual]);
                    }
                }
                None => {}
            }
        }
    }
}

fn resolves_to_variable(callee: &Reference) -> bool {
    matches!(callee, Reference::ResolvedNamed { symbol: ktrs_sema::hir::ResolvedSymbol::Callable(c), .. } if c.kind() != ktrs_sema::symbols::CallableKind::Function)
}
