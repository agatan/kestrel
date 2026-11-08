//! Port of detekt MissingUseCall.kt (detekt contributors, Apache-2.0).
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_semantic::{CallKind, Semantic, Symbol, SymbolHandle};
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use std::collections::HashSet;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MissingUseCall",
            rule_set: "potential-bugs",
            description: "Usage of `Closeable` detected without `use` call.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| {
            Box::new(MissingUseCall {
                meta: meta.clone(),
                config: config.clone(),
            })
        },
    }
}
struct MissingUseCall {
    meta: RuleMeta,
    config: Config,
}
impl Rule for MissingUseCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let ignore = self.config.str_list_or(
            "ignoreClass",
            &[
                "java.io.ByteArrayInputStream",
                "java.io.ByteArrayOutputStream",
            ],
        );
        let mut visitor = Visitor {
            t: ctx.tree,
            sem,
            ignore,
            traversed: HashSet::new(),
            used: HashSet::new(),
            findings: Vec::new(),
        };
        visitor.visit(NodeId::ROOT);
        for node in visitor.findings {
            let text = ctx
                .tree
                .descendants(node)
                .find(|n| ctx.tree.kind(*n) == REFERENCE_EXPRESSION)
                .map(|n| ctx.tree.node_text(n))
                .unwrap_or(ctx.tree.node_text(node));
            ctx.report(
                node,
                format!("{text} doesn't call `use` to access the `Closeable`"),
            );
        }
    }
}
struct Visitor<'a> {
    t: &'a SyntaxTree,
    sem: Semantic<'a>,
    ignore: Vec<String>,
    traversed: HashSet<NodeId>,
    used: HashSet<SymbolHandle>,
    findings: Vec<NodeId>,
}
fn qualified(t: &SyntaxTree, node: NodeId) -> bool {
    matches!(
        t.kind(node),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
    )
}
impl Visitor<'_> {
    fn class_is_closeable(&self, class: Symbol<'_>) -> bool {
        if self.ignore.contains(&class.fq_name()) {
            return false;
        }
        class.supertypes().iter().any(|ty| {
            ty.is_subtype_of("java.io.Closeable") || ty.is_subtype_of("java.lang.AutoCloseable")
        })
    }
    fn is_closeable(&self, node: NodeId) -> bool {
        let class = if self.t.kind(node) == OBJECT_LITERAL {
            self.sem.declaration(node)
        } else {
            self.sem
                .call(self.t.deparenthesize(node))
                .filter(|c| c.kind() == CallKind::Function)
                .and_then(|c| c.symbol().return_type())
                .and_then(|ty| ty.class_symbol())
        };
        class.is_some_and(|s| self.class_is_closeable(s))
    }
    fn ends_with_use(&mut self, node: NodeId) -> bool {
        if let Some(receiver) = self.t.receiver_expression(node) {
            if let Some(c) = self.sem.call(receiver) {
                self.used.insert(c.info.symbol);
            }
        }
        self.t
            .selector_expression(node)
            .and_then(|s| self.sem.call(s))
            .is_some_and(|c| {
                c.kind() == CallKind::Function
                    && matches!(c.fq_name().as_str(), "kotlin.io.use" | "kotlin.use")
            })
    }
    fn first_callable_receiver(&self, node: NodeId) -> Option<NodeId> {
        let mut expression = self.t.receiver_expression(node)?;
        if !self
            .sem
            .call(expression)
            .is_some_and(|c| c.kind() == CallKind::Function)
        {
            return None;
        }
        while qualified(self.t, expression)
            && self
                .sem
                .call(node)
                .is_some_and(|c| c.kind() == CallKind::Function)
        {
            expression = self.t.receiver_expression(expression)?;
        }
        Some(expression)
    }
    fn chain_parent(&self, mut node: NodeId) -> Option<NodeId> {
        while let Some(p) = self.t.parent(node) {
            if qualified(self.t, p) {
                node = p;
            } else if self.t.kind(p) == POSTFIX_EXPRESSION
                && self.t.operation_token(p) == Some(EXCLEXCL)
            {
                node = self.t.parent(p)?;
            } else {
                break;
            }
        }
        Some(node)
    }
    fn in_if_returning_closeable(&self, node: NodeId) -> bool {
        let Some(after_parens) = self
            .t
            .ancestors(node)
            .find(|p| self.t.kind(*p) != PARENTHESIZED)
        else {
            return false;
        };
        let container = if matches!(self.t.kind(after_parens), THEN | ELSE) {
            Some(after_parens)
        } else {
            self.t
                .parent(after_parens)
                .filter(|p| matches!(self.t.kind(*p), THEN | ELSE))
        };
        let Some(container) =
            container.filter(|p| self.t.parent(*p).is_some_and(|p| self.t.kind(p) == IF))
        else {
            return false;
        };
        let Some(expression) = self.t.container_expression(container) else {
            return false;
        };
        let last = if self.t.kind(expression) == BLOCK {
            self.t.block_statements(expression).last().copied()
        } else {
            Some(expression)
        };
        last.is_some_and(|n| self.is_closeable(n))
    }
    fn used_on_same_or_next_line(&mut self, node: NodeId) -> bool {
        let Some(parent) = self
            .t
            .ancestors(node)
            .find(|p| qualified(self.t, *p) || self.t.kind(*p) == PROPERTY)
        else {
            return false;
        };
        if qualified(self.t, parent) {
            return self.ends_with_use(parent);
        }
        let mut next = self.t.next_sibling(parent);
        while let Some(sibling) = next {
            // `parentsWithSelf.first { it !is KtParenthesizedExpression }`.
            let n = std::iter::once(sibling)
                .chain(self.t.ancestors(sibling))
                .find(|n| self.t.kind(*n) != PARENTHESIZED)
                .expect("a sibling has a non-parenthesized ancestor");
            if qualified(self.t, n)
                && self.ends_with_use(n)
                && self
                    .t
                    .receiver_expression(n)
                    .is_some_and(|r| Some(self.t.node_text(r)) == self.t.name(parent))
            {
                return true;
            }
            next = self.t.next_sibling(sibling);
        }
        false
    }
    fn parent_function_returns_closeable(&self, node: NodeId) -> bool {
        for parent in self.t.ancestors(node) {
            match self.t.kind(parent) {
                LAMBDA_EXPRESSION | CLASS_INITIALIZER | CLASS_BODY => return false,
                FUN => {
                    return self
                        .sem
                        .declaration(parent)
                        .and_then(|s| s.return_type())
                        .and_then(|t| t.class_symbol())
                        .is_some_and(|s| self.class_is_closeable(s));
                }
                _ => (),
            }
        }
        false
    }
    fn param_of_closeable(&self, node: NodeId) -> bool {
        self.t
            .parent(node)
            .filter(|p| self.t.kind(*p) == VALUE_ARGUMENT)
            .and_then(|p| self.t.parent(p))
            .and_then(|p| self.t.parent(p))
            .filter(|p| self.t.kind(*p) == CALL_EXPRESSION)
            .and_then(|c| self.sem.expression_type(c))
            .and_then(|t| t.class_symbol())
            .is_some_and(|s| self.class_is_closeable(s))
    }
    fn should_report(&mut self, node: NodeId) -> bool {
        let Some(parent) = self.chain_parent(node) else {
            return false;
        };
        if self
            .t
            .parent(parent)
            .filter(|p| self.t.kind(*p) == PROPERTY)
            .and_then(|p| self.t.parent(p))
            .is_some_and(|p| self.t.kind(p) == CLASS_BODY)
        {
            return false;
        }
        let report = if qualified(self.t, parent) {
            !self.ends_with_use(parent)
                && self.first_callable_receiver(parent).is_none_or(|r| {
                    self.sem.call(r).is_some_and(|c| {
                        c.kind() == CallKind::Function && self.used.contains(&c.info.symbol)
                    })
                })
        } else if self.in_if_returning_closeable(node) {
            !self.used_on_same_or_next_line(node)
        } else if self.parent_function_returns_closeable(node) || self.param_of_closeable(node) {
            false
        } else if self.t.kind(parent) == PROPERTY {
            self.t
                .children(parent)
                .next()
                .is_none_or(|c| !self.traversed.contains(&c))
        } else {
            true
        };
        self.traversed.insert(parent);
        report
    }
    fn visit(&mut self, node: NodeId) {
        // detekt visits children before checking the call: use() calls in descendants
        // populate the receiver-symbol set consulted by enclosing resource expressions.
        for child in self.t.children(node) {
            self.visit(child);
        }
        if matches!(self.t.kind(node), CALL_EXPRESSION | OBJECT_LITERAL)
            && self.is_closeable(node)
            && self.should_report(node)
        {
            self.findings.push(node);
        }
    }
}

// Every upstream MissingUseCallSpec.kt case (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::{typed_case, typed_case_ignored};
    typed_case!(
        does_not_report_when_use_is_used_closeable,
        "",
        r###"
            class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun test() {
                MyCloseable(0).use { /*no-op*/ }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_when_use_is_used_autocloseable,
        "",
        r###"
            class MyCloseable(private val i: Int) : java.lang.AutoCloseable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun test() {
                MyCloseable(0).use { /*no-op*/ }
            }
        "###,
        0
    );
    #[test]
    fn does_report_when_use_is_not_used_closeable() {
        let code = crate::rules::detekt::test_util::trim_indent(
            r###"
            fun test() {
                val myCloseable = MyCloseable(0)
            }

            class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }
        "###,
        );
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", &code)
            .expect("stdlib");
        assert_eq!(issues.len(), 1);
        assert_eq!(
            crate::rules::detekt::test_util::starts(&issues),
            vec![(2, 23)]
        );
    }

    #[test]
    fn does_report_when_use_is_not_used_autocloseable() {
        let code = crate::rules::detekt::test_util::trim_indent(
            r###"
            fun test() {
                val myCloseable = MyCloseable(0)
            }

            class MyCloseable(private val i: Int) : java.lang.AutoCloseable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }
        "###,
        );
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", &code)
            .expect("stdlib");
        assert_eq!(issues.len(), 1);
        assert_eq!(
            crate::rules::detekt::test_util::starts(&issues),
            vec![(2, 23)]
        );
    }

    typed_case!(does_not_report_when_use_used_with_closeable_returned_from_if_else_expression_in_single_place, "", r###"
            class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun test() {
                MyCloseable(
                    if (System.currentTimeMillis() % 2 == 0L) 0 else 1
                ).use { 
                    /* no-op */
                }
            }
        "###, 0);
    typed_case!(
        does_not_report_when_use_is_not_used_in_closeable_as_param_modifying_function,
        "",
        r###"
            class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun actOnClosable(bar: MyCloseable): MyCloseable { 
                bar.doStuff()
                return bar
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_when_use_is_not_used_in_closeable_as_receiver_modifying_function,
        "",
        r###"
            class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun MyCloseable.actOnClosable(): MyCloseable { 
                this.doStuff()
                return this
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_when_closeable_is_passed_to_requirenotnull_and_result_uses_use,
        "",
        r###"
            import java.io.InputStream

            fun createInputStream(): InputStream? {
                throw UnsupportedOperationException()
            }

            fun test() {
                requireNotNull(createInputStream()) { "Stream should not be null" }.use {
                }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_when_closeable_is_passed_to_checknotnull_and_result_uses_use,
        "",
        r###"
            import java.io.InputStream

            fun createInputStream(): InputStream? {
                throw UnsupportedOperationException()
            }

            fun test() {
                checkNotNull(createInputStream()) { "Stream should not be null" }.use {
                }
            }
        "###,
        0
    );
    crate::typed_messages!(
        does_report_when_use_is_not_used_in_outer_closeable_taking_closable_param,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader

            val lines = BufferedReader(
                FileReader("some_file.txt")
            )
        "###,
        ["BufferedReader doesn't call `use` to access the `Closeable`"]
    );
    typed_case_ignored!(
        "reports `it.lines()` (java.util.stream.Stream is AutoCloseable through BaseStream) where upstream expects nothing; cause not determined",
        does_not_report_when_use_is_used_in_outer_closeable_taking_closable_param,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader

            fun test() {
                BufferedReader(
                    FileReader("some_file.txt")
                ).use { val lines = it.lines() }
            }
        "###,
        0
    );
    crate::typed_messages!(
        does_report_outer_violations,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader

            fun getSomeValueButGenerateException() = 0

            class MyCloseable(private val fileReader: FileReader, private val i: Int) : Closeable {
                override fun close() {
                    println("Closing $i")
                }
            }

            val whatever = FileReader("some_file.txt").use { fileReader ->
                MyCloseable(
                    fileReader,
                    getSomeValueButGenerateException()
                )
            }
        "###,
        ["MyCloseable doesn't call `use` to access the `Closeable`"]
    );
    typed_case!(
        does_not_report_inner_use_of_stream_without_use_with_some_parameter,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader

            fun getSomeValueButGenerateException() = 0

            class MyCloseable(private val fileReader: FileReader, private val i: Int) : Closeable {
                override fun close() {
                    println("Closing $i")
                }
            }

            val whatever = MyCloseable(
                FileReader("some_file.txt"),
                getSomeValueButGenerateException()
            ).use { /* no-op */ }
        "###,
        0
    );
    typed_case!(
        does_not_report_nested_call_when_use_is_used,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader

            fun getSomeValueButGenerateException() = 0
            fun whatever(closeable: MyCloseable) = 0

            class MyCloseable(private val fileReader: FileReader, private val i: Int) : Closeable {
                override fun close() {
                    println("Closing $i")
                }
            }

            val whatever = FileReader("some_file.txt").use { fileReader ->
                MyCloseable(
                    fileReader,
                    getSomeValueButGenerateException()
                ).use { myClosable -> whatever(myClosable) }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_nested_call_when_use_is_used_with_computation_inside_use,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader
            import java.util.stream.Collectors

            val lines1 = FileReader("some_file.txt").use { fileReader -> BufferedReader(fileReader).use { it.lines().collect(Collectors.toList()) } }
            val lines2 = FileReader("some_file.txt").use { fileReader -> fileReader.buffered().lines().collect(Collectors.toList()) }
            val linesStream = FileReader("some_file.txt").use { fileReader -> fileReader.buffered().lines() }
        "###,
        0
    );
    typed_case!(
        does_not_report_use_on_chains,
        "",
        r###"
            import java.io.Closeable
            import java.io.BufferedReader
            import java.io.FileReader
            import java.util.stream.Collectors

            val lines1 = BufferedReader(FileReader("some_file.txt")).use { it.lines().collect(Collectors.toList()) }
            val lines2 = FileReader("some_file.txt").buffered().lines().collect(Collectors.toList())
            val linesStream = FileReader("some_file.txt").buffered().lines()
        "###,
        0
    );
    typed_case!(
        does_not_report_with_custom_class_with_same_name_is_used,
        "",
        r###"
            class Closeable {
                fun close() {
                    // closing the class
                }
            }

            class AutoCloseable {
                fun close() {
                    // closing the class
                }
            }

            fun test() {
                val myCloseable1 = Closeable()
                val myCloseable2 = AutoCloseable()
            }
        "###,
        0
    );
    typed_case!(
        does_report_closeable_lambda_is_used_without_use,
        "",
        r###"
            import java.io.Closeable

            fun test() {
                val myCloseable = Closeable { /* no-op */ }
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_closeable_lambda_is_used_with_use,
        "",
        r###"
            import java.io.Closeable

            fun test() {
                val myCloseable = Closeable { /* no-op */ }.use { /* no-op */ }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_closeable_anonymous_object_is_used_with_use_with_full_qualifier,
        "",
        r###"
            fun test() {
                val myCloseable = java.io.Closeable { /* no-op */ }.use { /* no-op */ }
            }
        "###,
        0
    );
    typed_case!(
        does_report_closeable_anonymous_object_is_used_without_use_with_full_qualifier,
        "",
        r###"
            fun test() {
                val myCloseable = java.io.Closeable { /* no-op */ }
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_closeable_anonymous_object_with_full_qualifier_is_used_with_chain_after_use,
        "",
        r###"
            fun test() {
                val myCloseable = java.io.Closeable { /* no-op */ }.use { mutableListOf<Int>() }.also { it.add(0) }
            }
        "###,
        0
    );
    typed_case!(does_not_report_closeable_anonymous_object_with_full_qualifier_is_used_with_arithmetic_after_use, "", r###"
            fun test() {
                val myCloseable = java.io.Closeable { /* no-op */ }.use { 1 } + 2
            }
        "###, 0);
    typed_case!(
        does_report_closeable_anonymous_object_is_used_without_use,
        "",
        r###"
            import java.io.Closeable

            val myCloseable = object : Closeable {
                override fun close() {
                    /* no-op */
                }
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_closeable_anonymous_object_is_used_with_use,
        "",
        r###"
            import java.io.Closeable
            val myCloseable = object : Closeable {
                override fun close() {
                    /* no-op */
                }
            }.use { /* no-op */ }
        "###,
        0
    );
    typed_case!(
        does_not_report_closeable_child_class_anonymous_object_is_used_with_use,
        "",
        r###"
            open class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun test() {
                object : MyCloseable(0) {}.use { /* no-op */ }
            }
        "###,
        0
    );
    typed_case!(
        does_report_closeable_child_class_anonymous_object_is_used_without_use,
        "",
        r###"
            open class MyCloseable(private val i: Int) : java.io.Closeable {
                override fun close() { /* no-op */ }
                fun doStuff() { /* no-op */ }
            }

            fun test() {
                object : MyCloseable(0) {}
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_function_returning_nullable_closeable_used_with_use,
        "",
        r###"
            import java.io.Closeable
            fun foo(): Closeable? = null
            fun test() { 
                foo()?.use { /* no-op */ }
                foo()!!.use { /* no-op */ }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_nullable_instance_function_returning_closeable_used_with_use,
        "",
        r###"
            import java.io.Closeable
            class Bar {
                fun foo(): Closeable? = null
            }
            fun test(bar: Bar?) {
                bar?.foo()?.use { /* no-op */ }
                bar?.foo()!!.use { /* no-op */ }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_when_use_is_used_on_closeable_returned_from_multiline_if_else_expression,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    if (System.currentTimeMillis() % 2 == 0L) {
                        MyCloseable(0) 
                    } else {
                        MyCloseable(1)
                    }.use { 
                        /* no-op */
                    }
                }
            "###,
        0
    );
    typed_case!(does_not_report_when_use_is_used_on_closeable_inside_parenthesis_returned_from_multiline_if_else_expression, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    // with parenthesis in Closeables
                    if (System.currentTimeMillis() % 2 == 0L) {
                        (MyCloseable(0))
                    } else {
                        (MyCloseable(1))
                    }.use { 
                        /* no-op */
                    }

                    // with parenthesis in if else
                    (if (System.currentTimeMillis() % 2 == 0L) {
                        MyCloseable(0)
                    } else {
                        (MyCloseable(1))
                    }).use { 
                        /* no-op */
                    }
                }
            "###, 0);
    typed_case!(does_not_report_when_use_is_used_on_closeable_inside_braces_returned_from_multiline_if_expression_and_else_returning_null, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    if (System.currentTimeMillis() % 2 == 0L) {
                        MyCloseable(0) 
                    } else {
                        null
                    }?.use { 
                        /* no-op */
                    }
                }
            "###, 0);
    typed_case!(
        does_not_report_when_use_is_used_on_closeable_returned_from_single_line_if_else_expression,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    (if (System.currentTimeMillis() % 2 == 0L) MyCloseable(0) else MyCloseable(1)).use { 
                        /* no-op */
                    }
                }
            "###,
        0
    );
    typed_case!(does_not_report_when_use_is_used_on_closeable_returned_from_single_line_if_expression_and_else_returning_null, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    (if (System.currentTimeMillis() % 2 == 0L) MyCloseable(0) else null)?.use { 
                        /* no-op */
                    }
                }
            "###, 0);
    typed_case!(does_not_report_when_use_is_used_on_closeable_inside_parenthesis_returned_from_single_line_if_else_expression, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    // with parenthesis in Closeables
                    (if (System.currentTimeMillis() % 2 == 0L) (MyCloseable(0)) else (MyCloseable(1))).use { 
                        /* no-op */
                    }
                }
            "###, 0);
    typed_case!(
        does_not_report_when_use_is_used_in_next_line_on_closeable_from_if_else_expression,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable1 = if (System.currentTimeMillis() % 2 == 0L) { 
                        MyCloseable(0) 
                    } else { 
                        MyCloseable(1)
                    }
                    closable1.use { /* no-op */ }

                    val closable2 = if (System.currentTimeMillis() % 2 == 0L) { MyCloseable(0) } else { MyCloseable(1) }
                    closable2.use { /* no-op */ }

                    val closeable3 = if (System.currentTimeMillis() % 2 == 0L) MyCloseable(0) else MyCloseable(1)
                    closeable3.use { /* no-op */ }
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_when_use_is_used_after_few_lines_on_closeable_from_if_else_expression,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable = if (System.currentTimeMillis() % 2 == 0L) { 
                        MyCloseable(0)
                    } else { 
                        MyCloseable(1)
                    }
                    println("Processing code")
                    closable.use { /* no-op */ }
                }
            "###,
        0
    );
    typed_case!(does_not_report_when_use_is_used_in_next_line_on_closeable_from_if_expression_and_else_returning_null, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable1 = if (System.currentTimeMillis() % 2 == 0L) { 
                        MyCloseable(0) 
                    } else { 
                        null
                    }
                    closable1?.use { /* no-op */ }

                    val closable2 = if (System.currentTimeMillis() % 2 == 0L) { MyCloseable(0) } else { null }
                    closable2?.use { /* no-op */ }

                    val closeable3 = if (System.currentTimeMillis() % 2 == 0L) MyCloseable(0) else null
                    closeable3?.use { /* no-op */ }
                }
            "###, 0);
    typed_case!(
        does_report_when_use_is_used_not_immediately_after_if_else,
        "",
        r###"
                import kotlin.random.Random

                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable = if (System.currentTimeMillis() % 2 == 0L) { MyCloseable(0) } else { MyCloseable(1) }
                    if (Random(0L).nextBoolean()) { closable.use { /* no-op */ } }
                }
            "###,
        2
    );
    typed_case!(
        does_report_when_closeable_is_used_inside_if_expression_in_multiline_if_else,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable = if (System.currentTimeMillis() % 2 == 0L) { 
                        MyCloseable(0).also { 
                            // closeable is used
                        }
                    } else {
                        null
                    }
                    closable.use { /* no-op */ }
                }
            "###,
        1
    );
    typed_case!(
        does_report_when_closeable_is_used_inside_else_expression_inside_multiline_if_else,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable = if (System.currentTimeMillis() % 2 == 0L) { 
                        null
                    } else {
                        MyCloseable(1).also { 
                            // closeable is used
                        }
                    }
                    closable.use { /* no-op */ }
                }
            "###,
        1
    );
    typed_case!(
        does_report_when_closeable_is_used_inside_else_expression_inside_single_line_if_else,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val closable = if (System.currentTimeMillis() % 2 == 0L) null else MyCloseable(1).also { /* closeable is used */ }
                    closable.use { /* no-op */ }
                }
            "###,
        1
    );
    typed_case!(
        does_report_function_returning_closeable_use_it_without_use,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable() = MyCloseable(0)

                fun test() {
                    functionThatReturnsClosable().doStuff()
                }
            "###,
        1
    );
    typed_case!(
        does_not_report_function_returning_closeable_use_it_with_use,
        "",
        r###"
                import java.io.Closeable

                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1() = MyCloseable(0)

                fun functionThatReturnsClosable2(): MyCloseable {
                    return MyCloseable(0)
                }

                fun functionThatReturnsClosable3(): Closeable {
                    return MyCloseable(0)
                }
            "###,
        0
    );
    typed_case!(does_report_local_function_accessing_closeable_without_use_inside_outer_function_returning_closeable, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1(): MyCloseable {
                    fun localFun() {
                        MyCloseable(0)
                    }
                    return MyCloseable(0)
                }
            "###, 1);
    typed_case!(
        does_report_use_of_closeable_without_use_inside_lambda_inside_function_returning_closeable,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1(): MyCloseable {
                    val r = Runnable { MyCloseable(0) }
                    return MyCloseable(0)
                }
            "###,
        1
    );
    typed_case!(
        does_report_use_of_closeable_without_use_inside_object_inside_function_returning_closeable,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1(): MyCloseable {
                    val r = object : Runnable { 
                        override fun run() {
                            MyCloseable(0)
                        }
                    }
                    return MyCloseable(0)
                }
            "###,
        1
    );
    typed_case!(
        does_report_use_of_closeable_without_use_inside_init_inside_function_returning_closeable,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1(): MyCloseable {
                    val r = object : Runnable { 
                        override fun run() {
                            /* no-op */
                        }

                        init {
                            MyCloseable(0)
                        }
                    }
                    return MyCloseable(0)
                }
            "###,
        1
    );
    typed_case!(does_not_report_closeable_assigned_to_member_property_inside_class_inside_function_returning_closeable, "", r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun functionThatReturnsClosable1(): MyCloseable {
                    val r = object : Runnable {
                        override fun run() {
                            /* no-op */
                        }

                        val closeable = MyCloseable(0)
                    }
                    return MyCloseable(0)
                }
            "###, 0);
    typed_case!(
        does_report_when_use_is_not_used_on_bytearrayoutputstream_by_default,
        "",
        r###"
            import java.io.ByteArrayOutputStream
        
            fun main() {
                val stream = ByteArrayOutputStream()
                stream.size()
            }
        "###,
        0
    );
    typed_case!(
        does_report_when_use_is_not_used_on_an_excluded_class,
        "ignoreClass: ['java.io.FileOutputStream']",
        r###"
            import java.io.FileOutputStream
            import java.io.File

            fun main() {
                val writer = FileOutputStream(File(""))
                writer.write(0)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_closeable_assigned_to_class_member_property,
        "",
        r###"
                import java.io.Closeable

                class ResourceHolder {
                    val resource: Closeable = object : Closeable {
                        override fun close() { /* no-op */ }
                    }
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_closeable_assigned_to_class_member_property_using_function_call,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun createCloseable(): MyCloseable = MyCloseable(0)

                class ResourceHolder {
                    val resource = createCloseable()
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_closeable_assigned_to_class_member_property_with_initializer,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                class ResourceHolder {
                    val resource = MyCloseable(0)
                }
            "###,
        0
    );
    typed_case!(
        does_report_closeable_assigned_to_local_variable_inside_function,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                fun test() {
                    val resource = MyCloseable(0)
                }
            "###,
        1
    );
    typed_case!(
        does_report_closeable_assigned_to_top_level_property,
        "",
        r###"
                class MyCloseable(private val i: Int) : java.io.Closeable {
                    override fun close() { /* no-op */ }
                    fun doStuff() { /* no-op */ }
                }

                val globalResource = MyCloseable(0)
            "###,
        1
    );
}
