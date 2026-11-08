//! detekt rule set port.

use ktrs_syntax::NodeId;

use crate::psi::Psi;
use crate::rule::{FileContext, RuleProvider};

pub mod metrics;

mod cognitive_complex_method;
mod complex_condition;
mod complex_interface;
mod cyclomatic_complex_method;
mod labeled_expression;
mod large_class;
mod long_method;
mod method_overloading;
mod nested_block_depth;
mod string_literal_duplication;
mod too_many_functions;

// Rules requiring type resolution.
mod long_parameter_list;
mod named_arguments;
mod nested_scope_functions;
mod replace_safe_call_chain_with_run;

/// In detekt's ComplexityProvider order (rules requiring type resolution are not ported).
pub fn providers() -> Vec<RuleProvider> {
    vec![
        named_arguments::provider(),
        nested_scope_functions::provider(),
        replace_safe_call_chain_with_run::provider(),
        long_method::provider(),
        large_class::provider(),
        complex_interface::provider(),
        cyclomatic_complex_method::provider(),
        cognitive_complex_method::provider(),
        string_literal_duplication::provider(),
        method_overloading::provider(),
        nested_block_depth::provider(),
        too_many_functions::provider(),
        complex_condition::provider(),
        labeled_expression::provider(),
        long_parameter_list::provider(),
    ]
}

/// `Finding(Entity.atName(decl), message)`.
fn report_at_name(ctx: &mut FileContext<'_>, decl: NodeId, message: String) {
    let t = ctx.tree;
    let n = t.node(t.name_or_self(decl));
    let (start, end) = (n.start, n.end);
    ctx.report_range(decl, start, end, message);
}

/// `KtNamedDeclaration.nameAsSafeName` as text.
fn name_as_safe_name<'a>(ctx: &FileContext<'a>, decl: NodeId) -> &'a str {
    ctx.tree.name(decl).unwrap_or("<no name provided>")
}

/// `KtNamedDeclaration.name` interpolated into a Kotlin string (`null` when absent).
fn name_or_null<'a>(ctx: &FileContext<'a>, decl: NodeId) -> &'a str {
    ctx.tree.name(decl).unwrap_or("null")
}

/// Functions the detekt rules see when their `visitNamedFunction` does not call `super`: the
/// visitor never enters a named function, so only functions without an enclosing one are visited.
fn outermost_functions<'a>(ctx: &FileContext<'a>) -> impl Iterator<Item = NodeId> + 'a {
    let t = ctx.tree;
    ctx.nodes(ktrs_syntax::kind::SyntaxKind::FUN)
        .iter()
        .copied()
        .filter(move |f| t.ancestor_of_kind(*f, ktrs_syntax::kind::SyntaxKind::FUN).is_none())
}
