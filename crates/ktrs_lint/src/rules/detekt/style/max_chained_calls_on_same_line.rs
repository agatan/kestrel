//! Port of detekt MaxChainedCallsOnSameLine.kt (Apache-2.0).
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_semantic::Semantic;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MaxChainedCallsOnSameLine",
            rule_set: "style",
            description: "Chained calls beyond the maximum should be wrapped to a new line.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| {
            Box::new(MaxChainedCallsOnSameLine {
                meta: meta.clone(),
                maximum: config.int_or("maxChainedCalls", 5),
            })
        },
    }
}
struct MaxChainedCallsOnSameLine {
    meta: RuleMeta,
    maximum: i64,
}
impl Rule for MaxChainedCallsOnSameLine {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for node in ctx
            .nodes(DOT_QUALIFIED_EXPRESSION)
            .iter()
            .chain(ctx.nodes(SAFE_ACCESS_EXPRESSION))
            .copied()
        {
            if let Some(parent) = t.parent(node) {
                if qualified(t, parent) && !new_line(t, parent) {
                    continue;
                }
                if matches!(t.kind(parent), IMPORT_DIRECTIVE | PACKAGE_DIRECTIVE) {
                    continue;
                }
            }
            let count = count_calls(t, sem, node) + 1;
            if count > self.maximum {
                ctx.report(node, format!("{count} chained calls on a single line; more than {} calls should be wrapped to a new line.", self.maximum));
            }
        }
    }
}
fn qualified(t: &SyntaxTree, node: NodeId) -> bool {
    matches!(
        t.kind(node),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
    )
}
fn count_calls(t: &SyntaxTree, sem: Semantic<'_>, node: NodeId) -> i64 {
    if qualified(t, node) {
        let Some(receiver) = t.receiver_expression(node) else {
            return 0;
        };
        let selected = if qualified(t, receiver) {
            t.selector_expression(receiver).unwrap_or(receiver)
        } else {
            receiver
        };
        let reference = t.kind(selected) == REFERENCE_EXPRESSION;
        if reference
            && (sem.is_package_reference(selected)
                || sem
                    .reference(selected)
                    .is_some_and(|s| s.kind().is_class_like()))
            || new_line(t, node)
        {
            0
        } else {
            count_calls(t, sem, receiver) + 1
        }
    } else if matches!(t.kind(node), PREFIX_EXPRESSION | POSTFIX_EXPRESSION) {
        t.unary_base(node)
            .map_or(0, |base| count_calls(t, sem, base))
    } else {
        0
    }
}
fn new_line(t: &SyntaxTree, node: NodeId) -> bool {
    let (Some(receiver), Some(selector)) =
        (t.receiver_expression(node), t.selector_expression(node))
    else {
        return false;
    };
    let mut passed = false;
    let mut stack = vec![receiver];
    let mut call = None;
    while let Some(n) = stack.pop() {
        if n != receiver && passed && t.kind(n) == DOT_QUALIFIED_EXPRESSION {
            continue;
        }
        if t.kind(n) == DOT_QUALIFIED_EXPRESSION {
            passed = true;
        }
        if n != receiver && t.kind(n) == CALL_EXPRESSION {
            call = Some(n);
            break;
        }
        let children = t.child_nodes(n).collect::<Vec<_>>();
        stack.extend(children.into_iter().rev());
    }
    let end = call
        .and_then(|c| t.callee_expression(c))
        .map_or(t.node(receiver).end - 1, |c| t.node(c).end - 1);
    t.text()[end as usize..(t.node(selector).start + 1) as usize].contains('\n')
}

#[cfg(test)]
mod tests {
    use crate::{typed_case, typed_messages};
    // does not report 2 calls on a single line with a max of 3
    typed_case!(
        upstream_1,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0)"###,
        0
    );
    // does not report 3 calls on a single line with a max of 3
    typed_case!(
        upstream_2,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).plus(0)"###,
        0
    );
    // reports 4 calls on a single line with a max of 3
    typed_case!(
        upstream_3,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).plus(0).plus(0)"###,
        1
    );
    // reports 4 calls on a single line with a max of 3 but with inlined lambda
    typed_case!(
        upstream_4,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).let { it }.plus(0)"###,
        1
    );
    // reports 4 safe qualified calls on a single line with a max of 3
    typed_case!(
        upstream_5,
        "maxChainedCalls: 3",
        r###"val a = 0?.plus(0)?.plus(0)?.plus(0)"###,
        1
    );
    // reports 1 safe qualified calls on a single line with a max of 1
    typed_case!(
        upstream_6,
        "maxChainedCalls: 1",
        r###"val a = 0?.plus(0)"###,
        1
    );
    // reports 4 non-null asserted calls on a single line with a max of 3
    typed_case!(
        upstream_7,
        "maxChainedCalls: 3",
        r###"val a = 0!!.plus(0)!!.plus(0)!!.plus(0)"###,
        1
    );
    // reports 1 non-null asserted calls on a single line with a max of 1
    typed_case!(
        upstream_8,
        "maxChainedCalls: 1",
        r###"val a = 0!!.plus(0)"###,
        1
    );
    // reports once for 7 calls on a single line with a max of 3
    typed_case!(
        upstream_9,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).plus(0).plus(0).plus(0).plus(0).plus(0)"###,
        1
    );
    // reports once for 2 calls on a single line with a max of 1
    typed_case!(
        upstream_10,
        "maxChainedCalls: 1",
        r###"val a = 0.plus(0)"###,
        1
    );
    // does not report 5 calls on separate lines with a max of 3
    typed_case!(
        upstream_11,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(0)
    .plus(0)
    .plus(0)
    .plus(0)"###,
        0
    );
    // does not report 3 calls on same line with wrapped calls with a max of 3
    typed_case!(
        upstream_12,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).plus(0)
    .plus(0).plus(0).plus(0)
    .plus(0).plus(0).plus(0)"###,
        0
    );
    // reports 4 calls on same line with wrapped calls with a max of 3
    typed_case!(
        upstream_13,
        "maxChainedCalls: 3",
        r###"val a = 0.plus(0).plus(0).plus(0)
    .plus(0)
    .plus(0)"###,
        1
    );
    // reports 4 calls on wrapped line with with a max of 3
    typed_case!(
        upstream_14,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(0)
    .plus(0).plus(0).plus(0).plus(0)
    .plus(0)"###,
        1
    );
    // does not report long imports
    typed_case!(
        upstream_15,
        "maxChainedCalls: 3",
        r###"import a.b.c.d.e val b = 2"###,
        0
    );
    // does not report long package declarations
    typed_case!(
        upstream_16,
        "maxChainedCalls: 3",
        r###"package a.b.c.d.e val b = 2"###,
        0
    );
    // does not count class references as chained calls
    typed_case!(
        upstream_17,
        "maxChainedCalls: 3",
        r###"sealed class Nav {
  object List : Nav() {
    sealed interface Params {
      object Groups : Params {
        enum class Source {
          Profiles
        }
      }
    }
  }
}
val x = Nav.List.Params.Groups.Source.Profiles"###,
        0
    );
    // does not count package references as chained calls
    typed_case!(
        upstream_18,
        "maxChainedCalls: 3",
        r###"val x = kotlin.math.floor(1.0).plus(1).plus(1)"###,
        0
    );
    // does report with package references as chained calls
    typed_case!(
        upstream_19,
        "maxChainedCalls: 3",
        r###"val x = kotlin.math.floor(1.0).plus(1).plus(1).plus(1)"###,
        1
    );
    // does not count a package reference as chained calls
    typed_case!(
        upstream_20,
        "maxChainedCalls: 3",
        r###"val x = kotlin.run { 1 }.plus(1).plus(1)"###,
        0
    );
    // does report with a package reference as chained calls
    typed_case!(
        upstream_21,
        "maxChainedCalls: 3",
        r###"@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run { 1 }.plus(1).plus(1).plus(1)"###,
        1
    );
    // does not report with property chained calls with 3 calls
    typed_case!(
        upstream_22,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.ulp.ulp"###,
        0
    );
    // does report with property chained calls with 4 calls
    typed_case!(
        upstream_23,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.ulp.ulp.ulp"###,
        1
    );
    // does not report with property chained calls with 3 calls in separate lines with a max of 1
    typed_case!(
        upstream_24,
        "maxChainedCalls: 1",
        r###"import kotlin.math.ulp

val x = 1.0
    .ulp
    .ulp
    .ulp"###,
        0
    );
    // does not report with mix normal and property chained calls with 3 calls with a max of 3
    typed_case!(
        upstream_25,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.plus(0)
    .plus(0)
    .ulp.ulp.ulp
    .plus(0)"###,
        0
    );
    // does report with mix normal and property chained calls with 4 calls
    typed_case!(
        upstream_26,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.plus(0)
    .plus(0)
    .ulp.ulp.ulp.ulp
    .plus(0)"###,
        1
    );
    // does not report 5 calls on separate lines with a max of 1
    typed_case!(
        upstream_27,
        "maxChainedCalls: 1",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0
    ).plus(
        0
    ).plus(
        0
    )"###,
        0
    );
    // does not report 5 calls with one and two in same line with a max of 2
    typed_case!(
        upstream_28,
        "maxChainedCalls: 2",
        r###"val a = 0.plus(
    0
).plus(
    0
).plus(
    0
).plus(
    0
)"###,
        0
    );
    // does report 2 calls with one and two in same line with a max of 1
    typed_case!(
        upstream_29,
        "maxChainedCalls: 1",
        r###"val a = 0.plus(
    0
)"###,
        1
    );
    // does not report 5 calls on separate lines with inlined lambda with a max of 1
    typed_case!(
        upstream_30,
        "maxChainedCalls: 1",
        r###"val a = 0
    .plus(
        0
    ).let{
        0
    }.plus(
        0
    ).plus(
        0
    )"###,
        0
    );
    // does not report 5 calls on separate lines with unsafe call with a max of 1
    typed_case!(
        upstream_31,
        "maxChainedCalls: 1",
        r###"val a = 0
    ?.plus(
        0
    )?.let{
        0
    }?.plus(
        0
    )?.plus(
        0
    )"###,
        0
    );
    // does not report 5 calls on separate lines with double bang with a max of 1
    typed_case!(
        upstream_32,
        "maxChainedCalls: 1",
        r###"val a = 0!!
    .plus(
        0
    )!!.let{
        0
    }!!.plus(
        0
    )!!.plus(
        0
    )"###,
        0
    );
    // does not report 3 calls on separate line mixed with the new style with a max of 3
    typed_case!(
        upstream_33,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).let{
        0
    }.plus(0).plus(0).plus(0)"###,
        0
    );
    // does not report 3 calls on separate line mixed with the new style ending with call in separate line
    typed_case!(
        upstream_34,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).let {
        0
    }.plus(0).plus(0).plus(0)
    .plus(
        1
    )"###,
        0
    );
    // does report 4 calls on separate line mixed with new style
    typed_case!(
        upstream_35,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0
    ).plus(0).plus(0).plus(0).plus(
        0
    ).plus(
        0
    )"###,
        1
    );
    // does report 4 calls on separate line after inlined lambda mixed with new style
    typed_case!(
        upstream_36,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).let{
        0
    }.plus(0).plus(0).plus(0).plus(
        0
    ).plus(
        0
    )"###,
        1
    );
    // does not report with package references as chained calls ending with violation
    typed_case!(
        upstream_37,
        "maxChainedCalls: 3",
        r###"val x = kotlin.math.floor(
    1.0
).plus(
    1
).plus(
    1
).plus(
    1
).plus(1).plus(1).plus(1)"###,
        0
    );
    // does not count a package reference as chained calls
    typed_case!(
        upstream_38,
        "maxChainedCalls: 3",
        r###"@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run {
    1
}.plus(
    1
).plus(
    1
).plus(
    1
).plus(
    1
)"###,
        0
    );
    // does not report with a package reference and 3 chained variables
    typed_case!(
        upstream_39,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run { 1.0 }.plus(
    1
).ulp.ulp.ulp"###,
        0
    );
    // does report with a package reference and 4 chained variables violation
    typed_case!(
        upstream_40,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run { 1.0 }.plus(
    1
).ulp.ulp.ulp.ulp"###,
        1
    );
    // does report inner nested 4 calls on same line with a max of 3
    typed_case!(
        upstream_41,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0.plus(0).plus(0).plus(0)
    ).plus(
        0
    ).plus(
        0
    )"###,
        1
    );
    // does not report inner nested 3 calls on a same line with a max of 3
    typed_case!(
        upstream_42,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0.plus(0).plus(0)
    ).plus(
        0
    ).plus(
        0
    )"###,
        0
    );
    // does not report inner nested 3 calls with new style with a max of 3
    typed_case!(
        upstream_43,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0.plus(
            0
        ).plus(
            0
        ).plus(
            0
        ).plus(
            0
        )
    ).plus(
        0
    ).plus(
        0
    )"###,
        0
    );
    typed_messages!(
        message_6,
        "maxChainedCalls: 1",
        r###"val a = 0?.plus(0)"###,
        ["2 chained calls on a single line; more than 1 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_8,
        "maxChainedCalls: 1",
        r###"val a = 0!!.plus(0)"###,
        ["2 chained calls on a single line; more than 1 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_10,
        "maxChainedCalls: 1",
        r###"val a = 0.plus(0)"###,
        ["2 chained calls on a single line; more than 1 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_19,
        "maxChainedCalls: 3",
        r###"val x = kotlin.math.floor(1.0).plus(1).plus(1).plus(1)"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_21,
        "maxChainedCalls: 3",
        r###"@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run { 1 }.plus(1).plus(1).plus(1)"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_23,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.ulp.ulp.ulp"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_26,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

val x = 1.0.plus(0)
    .plus(0)
    .ulp.ulp.ulp.ulp
    .plus(0)"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_29,
        "maxChainedCalls: 1",
        r###"val a = 0.plus(
    0
)"###,
        ["2 chained calls on a single line; more than 1 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_35,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0
    ).plus(0).plus(0).plus(0).plus(
        0
    ).plus(
        0
    )"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_36,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).let{
        0
    }.plus(0).plus(0).plus(0).plus(
        0
    ).plus(
        0
    )"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_40,
        "maxChainedCalls: 3",
        r###"import kotlin.math.ulp

@Suppress("RemoveRedundantQualifierName")
val x = kotlin.run { 1.0 }.plus(
    1
).ulp.ulp.ulp.ulp"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
    typed_messages!(
        message_41,
        "maxChainedCalls: 3",
        r###"val a = 0
    .plus(
        0
    ).plus(
        0.plus(0).plus(0).plus(0)
    ).plus(
        0
    ).plus(
        0
    )"###,
        ["4 chained calls on a single line; more than 3 calls should be wrapped to a new line."]
    );
}
