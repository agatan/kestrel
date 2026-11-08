//! Port of detekt NullCheckOnMutableProperty.kt (detekt contributors, Apache-2.0).
use crate::psi::Psi;
use ktrs_semantic::Semantic;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use std::collections::{HashMap, HashSet};

crate::simple_typed_rule!(
    NullCheckOnMutableProperty,
    "NullCheckOnMutableProperty",
    "potential-bugs",
    "Checking nullability on a mutable property is not useful because the property may be set to null afterwards.",
    false,
    |ctx, sem, _meta| {
        let mut visitor = Visitor {
            tree: ctx.tree,
            sem,
            mutable: HashSet::new(),
            candidates: HashMap::new(),
            findings: Vec::new(),
        };
        visitor.visit(NodeId::ROOT);
        for (node, fq) in visitor.findings {
            ctx.report(
                node,
                format!("Null-check is being called on mutable property '{fq}'."),
            );
        }
    }
);
struct Visitor<'a> {
    tree: &'a SyntaxTree,
    sem: Semantic<'a>,
    mutable: HashSet<String>,
    candidates: HashMap<String, Vec<NodeId>>,
    findings: Vec<(NodeId, String)>,
}
impl Visitor<'_> {
    fn non_null_checks(&self, node: NodeId, out: &mut Vec<NodeId>) {
        let t = self.tree;
        if t.kind(node) != BINARY_EXPRESSION {
            return;
        }
        if t.is_null_check(node, false) {
            out.push(node);
        } else {
            if let Some(l) = t.binary_left(node) {
                self.non_null_checks(l, out);
            }
            if let Some(r) = t.binary_right(node) {
                self.non_null_checks(r, out);
            }
        }
    }
    fn visit(&mut self, node: NodeId) {
        let t = self.tree;
        let mut added = Vec::new();
        if t.kind(node) == IF {
            let mut checks = Vec::new();
            if let Some(c) = t.if_condition(node) {
                self.non_null_checks(c, &mut checks);
            }
            for check in checks {
                let reference = if t.binary_left(check).is_some_and(|l| t.kind(l) == NULL) {
                    t.binary_right(check)
                } else {
                    t.binary_left(check)
                };
                if let Some(s) = reference
                    .filter(|r| t.kind(*r) == REFERENCE_EXPRESSION)
                    .and_then(|r| self.sem.reference(r))
                {
                    let fq = s.fq_name();
                    if !s.info().is_local && self.mutable.contains(&fq) {
                        self.candidates.entry(fq.clone()).or_default().push(node);
                        added.push(fq);
                    }
                }
            }
        }
        for child in t.children(node) {
            self.visit(child);
        }
        if t.kind(node) == PRIMARY_CONSTRUCTOR {
            // Constructor parameters and their generated properties are distinct symbols.
            // Track the property callable IDs, which are also returned for guarded reads.
            if let Some(class) = t
                .ancestors(node)
                .find(|n| t.kind(*n) == CLASS)
                .and_then(|c| self.sem.declaration(c))
            {
                for member in class.declared_members() {
                    if member.info().modifiers.is_var
                        && member.declaration_node().is_some_and(|n| {
                            t.kind(n) == VALUE_PARAMETER && t.ancestors(n).any(|p| p == node)
                        })
                    {
                        self.mutable.insert(member.fq_name());
                    }
                }
            }
        }
        if t.kind(node) == PROPERTY && (t.is_var(node) || t.property_accessor(node, true).is_some())
        {
            if let Some(s) = self.sem.declaration(node).filter(|s| !s.info().is_local) {
                self.mutable.insert(s.fq_name());
            }
        }
        if t.kind(node) == REFERENCE_EXPRESSION {
            if let Some(s) = self.sem.reference(node).filter(|s| !s.info().is_local) {
                let fq = s.fq_name();
                let is_check = t.parent(node).is_some_and(|p| {
                    t.kind(p) == BINARY_EXPRESSION
                        && (t.is_null_check(p, true) || t.is_null_check(p, false))
                });
                if !is_check {
                    if let Some(if_) = self.candidates.get(&fq).and_then(|v| v.last()).copied() {
                        if !self.findings.contains(&(if_, fq.clone())) {
                            self.findings.push((if_, fq));
                        }
                    }
                }
            }
        }
        for fq in added {
            self.candidates
                .get_mut(&fq)
                .expect("candidate inserted")
                .pop();
        }
    }
}

// Every upstream NullCheckOnMutablePropertySpec.kt case (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        should_report_a_null_check_on_a_mutable_constructor_property,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (a != null) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_a_null_check_on_a_mutable_property_in_non_initial_clauses_in_an_if_statement,
        "",
        r###"
            class A(private var a: Int?, private val b: Int) {
                fun foo() {
                    if (b == 5 && a != null) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_a_null_check_on_a_mutable_property_used_in_the_same_if_statement,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (a != null && a == 2) {
                        println("a is 2")
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_on_a_mutable_property_that_is_not_subject_to_a_double_bang,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (a != null) {
                        println(a)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_on_a_mutable_property_even_if_it_is_checked_multiple_times,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (a != null) {
                        if (a == null) {
                            return
                        }
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_not_report_when_the_checked_property_is_not_used_afterwards,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (a != null) {
                        println("'a' is not null")
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_not_report_a_null_check_on_a_shadowed_property,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    val a = a
                    if (a != null) {
                        println(2 + a)
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_not_report_a_null_check_on_a_non_mutable_constructor_property,
        "",
        r###"
            class A(private val a: Int?) {
                fun foo() {
                    if (a != null) {
                        println(2 + a)
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_report_a_null_check_on_a_mutable_class_property,
        "",
        r###"
            class A {
                private var a: Int? = 5
                fun foo() {
                    if (a != null) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_not_report_a_null_check_on_a_val_property,
        "",
        r###"
            class A {
                private val a: Int? = 5
                fun foo() {
                    if (a != null) {
                        println(2 + a)
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_report_a_null_check_on_a_val_property_with_a_getter,
        "",
        r###"
            import kotlin.random.Random
            
            class A {
                private val a: Int?
                    get() = genA()
                fun foo() {
                    if (a != null) {
                        println(2 + a!!)
                    }
                }
                private fun genA(): Int? {
                    val randInt = Random.nextInt()
                    return if (randInt % 2 == 0) randInt else null
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_a_null_check_conducted_within_an_inner_class,
        "",
        r###"
            class A(private var a: Int?) {
                inner class B {
                    fun foo() {
                        if (a != null) {
                            println(2 + a!!)
                        }
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_an_inner_class_mutable_property,
        "",
        r###"
            class A(private val a: Int?) {
                inner class B(private var a: Int) {
                    fun foo() {
                        if (a != null) {
                            println(2 + a!!)
                        }
                    }
                }
            
                fun foo() {
                    if (a != null) {
                        println(2 + a)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_report_a_null_check_on_a_mutable_file_property,
        "",
        r###"
            private var a: Int? = 5
            
            class A {
                fun foo() {
                    if (a != null) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_not_report_a_null_check_on_a_non_mutable_file_property,
        "",
        r###"
            private val a: Int? = 5
            
            class A {
                fun foo() {
                    if (a != null) {
                        println(2 + a)
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_report_a_null_check_when_null_is_the_first_element_in_the_if_statement,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    if (null != a) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        should_not_report_when_the_if_expression_has_no_explicit_null_value,
        "",
        r###"
            class A(private var a: Int?) {
                fun foo() {
                    val otherA = null
                    if (a != otherA) {
                        println(2 + a!!)
                    }
                }
            }
        "###,
        0
    );
    typed_case!(
        should_not_report_a_null_check_on_a_function,
        "",
        r###"
            class A {
                private fun otherFoo(): Int? {
                    return null
                }
                fun foo() {
                    if (otherFoo() != null) {
                        println(2 + otherFoo()!!)
                    }
                }
            }
        "###,
        0
    );
}
