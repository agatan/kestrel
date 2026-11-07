//! Helpers shared by the ports of detekt rules that require type resolution
//! (detekt-psi-utils' Analysis API extensions, Copyright detekt contributors, Apache License 2.0;
//! modified: translated to Rust).

use ktrs_semantic::Semantic;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;

/// Defines `provider()` and a unit rule struct whose `check` is `$check(ctx, sem, meta)`, for
/// rules without configuration.
#[macro_export]
macro_rules! simple_typed_rule {
    ($ty:ident, $id:literal, $set:literal, $desc:expr, $active:expr, $check:expr) => {
        pub fn provider() -> $crate::rule::RuleProvider {
            $crate::rule::RuleProvider {
                meta: $crate::rule::RuleMeta { id: $id, rule_set: $set, description: $desc, active_by_default: $active, requires_types: true, autocorrect: false },
                create: |meta, _config| Box::new($ty { meta: meta.clone() }),
            }
        }

        struct $ty {
            meta: $crate::rule::RuleMeta,
        }

        impl $crate::rule::Rule for $ty {
            fn meta(&self) -> &$crate::rule::RuleMeta {
                &self.meta
            }
            fn check(&self, ctx: &mut $crate::rule::FileContext<'_>) {
                let Some(sem) = ctx.semantic() else { return };
                let f: fn(&mut $crate::rule::FileContext<'_>, ktrs_semantic::Semantic<'_>, &$crate::rule::RuleMeta) = $check;
                f(ctx, sem, &self.meta);
            }
        }
    };
}

/// `KtCallExpression.isCalling(callableIds)`: the call resolves to a function with one of the
/// given FQ names (`resolveToCall()?.singleFunctionCallOrNull()?.symbol?.callableId`).
pub fn is_calling(sem: Semantic<'_>, call: NodeId, fq_names: &[&str]) -> bool {
    sem.call(call).is_some_and(|c| c.kind() == ktrs_semantic::CallKind::Function && fq_names.contains(&c.fq_name().as_str()))
}

/// `KtValueArgument.isString()`: a string template or an expression of type `String`.
pub fn is_string_argument(t: &SyntaxTree, sem: Semantic<'_>, arg: NodeId) -> bool {
    let Some(e) = t.argument_expression(arg) else { return false };
    t.kind(e) == STRING_TEMPLATE || sem.expression_type(e).is_some_and(|ty| ty.is_string())
}

/// `isEmptyOrSingleStringArgument()`.
pub fn is_empty_or_single_string_argument(t: &SyntaxTree, sem: Semantic<'_>, args: &[NodeId]) -> bool {
    args.is_empty() || (args.len() == 1 && is_string_argument(t, sem, args[0]))
}

/// `KtThrowExpression.isExceptionOfType<T>()`: the first call below the throw names `simple_name`.
pub fn is_exception_of_type(t: &SyntaxTree, throw: NodeId, simple_name: &str) -> bool {
    first_call(t, throw).and_then(|c| t.children(c).next()).is_some_and(|f| t.node_text(f) == simple_name)
}

/// `findDescendantOfType<KtCallExpression>()`.
pub fn first_call(t: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    t.descendants(node).find(|d| *d != node && t.kind(*d) == CALL_EXPRESSION)
}

/// `KtThrowExpression.arguments`.
pub fn throw_arguments(t: &SyntaxTree, throw: NodeId) -> Vec<NodeId> {
    first_call(t, throw).map(|c| t.value_arguments(c)).unwrap_or_default()
}

/// `KtThrowExpression.isEnclosedByConditionalStatement()`.
pub fn is_enclosed_by_conditional_statement(t: &SyntaxTree, throw: NodeId) -> bool {
    let is_container = |n: Option<NodeId>| n.is_some_and(|n| matches!(t.kind(n), THEN | ELSE | BODY));
    let parent = t.parent(throw);
    match parent.map(|p| t.kind(p)) {
        Some(THEN | ELSE | BODY) => true,
        Some(BLOCK) => is_container(parent.and_then(|p| t.parent(p))),
        _ => false,
    }
}

/// `KtBinaryExpression.isNonNullCheck()`.
pub fn is_non_null_check(t: &SyntaxTree, binary: NodeId) -> bool {
    t.kind(binary) == BINARY_EXPRESSION
        && t.operation_token(binary) == Some(EXCLEQ)
        && (t.binary_left(binary).is_some_and(|l| t.node_text(l) == "null") || t.binary_right(binary).is_some_and(|r| t.node_text(r) == "null"))
}
