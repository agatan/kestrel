//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/VarCouldBeVal.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use std::collections::HashMap;

use ktrs_semantic::{Semantic, SymbolHandle};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "VarCouldBeVal", rule_set: "style", description: "Var declaration could be val.", active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| Box::new(VarCouldBeVal { meta: meta.clone(), ignore_lateinit_var: config.bool_or("ignoreLateinitVar", false) }),
    }
}

struct VarCouldBeVal {
    meta: RuleMeta,
    ignore_lateinit_var: bool,
}

impl Rule for VarCouldBeVal {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut v = AssignmentVisitor { t, sem, ignore_lateinit_var: self.ignore_lateinit_var, candidates: Vec::new(), assignments: HashMap::new(), escape_candidates: HashMap::new() };
        // The detekt visitor handles a node after its children (`super.visitX()` first).
        for n in post_order(t) {
            v.visit(n);
        }
        let found: Vec<NodeId> = v.candidates.iter().copied().filter(|d| !v.has_assignments(*d)).collect();
        for d in found {
            let name = t.name(d).unwrap_or("<no name provided>");
            ctx.report(d, format!("Variable '{name}' could be val."));
        }
    }
}

fn post_order(t: &SyntaxTree) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![(NodeId::ROOT, false)];
    while let Some((n, done)) = stack.pop() {
        if done {
            out.push(n);
            continue;
        }
        stack.push((n, true));
        let children: Vec<NodeId> = t.children(n).filter(|c| !t.kind(*c).is_token()).collect();
        stack.extend(children.into_iter().rev().map(|c| (c, false)));
    }
    out
}

struct AssignmentVisitor<'a> {
    t: &'a SyntaxTree,
    sem: Semantic<'a>,
    ignore_lateinit_var: bool,
    candidates: Vec<NodeId>,
    assignments: HashMap<String, Vec<NodeId>>,
    escape_candidates: HashMap<SymbolHandle, Vec<NodeId>>,
}

impl AssignmentVisitor<'_> {
    fn visit(&mut self, n: NodeId) {
        let t = self.t;
        match t.kind(n) {
            FUN => {
                if t.equals_token(n).is_some() {
                    if let Some(body) = t.body_expression(n) {
                        self.evaluate_return(body);
                    }
                }
            }
            PROPERTY => {
                if self.is_declaration_candidate(n) && !self.candidates.contains(&n) {
                    self.candidates.push(n);
                }
                if let Some(init) = t.initializer(n) {
                    if let Some(symbol) = self.sem.declaration(n) {
                        self.evaluate_assignment(symbol.handle, init);
                    }
                }
            }
            PREFIX_EXPRESSION | POSTFIX_EXPRESSION => {
                if matches!(t.operation_token(n), Some(PLUSPLUS | MINUSMINUS)) {
                    if let Some(base) = t.unary_base(n) {
                        self.visit_assignment(base);
                    }
                }
            }
            BINARY_EXPRESSION => {
                if matches!(t.operation_token(n), Some(EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ)) {
                    let left = t.binary_left(n);
                    if let Some(l) = left {
                        self.visit_assignment(l);
                    }
                    if let (Some(l), Some(right)) = (left.filter(|l| t.kind(*l) == REFERENCE_EXPRESSION), t.binary_right(n)) {
                        if let Some(symbol) = self.sem.reference(l) {
                            self.evaluate_assignment(symbol.handle, right);
                        }
                    }
                }
            }
            RETURN => {
                if let Some(r) = t.returned_expression(n) {
                    self.evaluate_return(r);
                }
            }
            _ => {}
        }
    }

    fn has_assignments(&self, declaration: NodeId) -> bool {
        let name = self.t.name(declaration).unwrap_or("<no name provided>");
        let Some(assignments) = self.assignments.get(name) else { return false };
        let Some(symbol) = self.sem.declaration(declaration) else { return false };
        assignments.iter().any(|a| self.sem.call(*a).is_some_and(|c| c.kind() == ktrs_semantic::CallKind::VariableAccess && c.symbol() == symbol))
    }

    fn visit_assignment(&mut self, assigned: NodeId) {
        let t = self.t;
        let name_node = if matches!(t.kind(assigned), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) { t.selector_expression(assigned) } else { Some(assigned) };
        let Some(name_node) = name_node else { return };
        self.assignments.entry(t.node_text(name_node).to_owned()).or_default().push(assigned);
    }

    fn last_block_statement_or_this(&self, e: NodeId) -> NodeId {
        if self.t.kind(e) == BLOCK {
            self.t.block_statements(e).last().copied().unwrap_or(e)
        } else {
            e
        }
    }

    fn evaluate_assignment(&mut self, symbol: SymbolHandle, right: NodeId) {
        let t = self.t;
        match t.kind(right) {
            OBJECT_LITERAL => {
                let escaping: Vec<NodeId> = t.descendants(right).filter(|d| t.kind(*d) == PROPERTY && self.is_escape_candidate(*d)).collect();
                self.escape_candidates.insert(symbol, escaping);
            }
            IF => {
                for branch in [t.if_then(right), t.if_else(right)].into_iter().flatten() {
                    self.evaluate_assignment(symbol, branch);
                }
            }
            BLOCK => {
                let last = self.last_block_statement_or_this(right);
                if last != right {
                    self.evaluate_assignment(symbol, last);
                }
            }
            _ => {}
        }
    }

    fn evaluate_return(&mut self, returned: NodeId) {
        let t = self.t;
        match t.kind(returned) {
            OBJECT_LITERAL => {
                let escaping: Vec<NodeId> = t.descendants(returned).filter(|d| t.kind(*d) == PROPERTY && self.is_escape_candidate(*d)).collect();
                self.candidates.retain(|c| !escaping.contains(c));
            }
            REFERENCE_EXPRESSION => {
                if let Some(s) = self.sem.reference(returned) {
                    if let Some(escaping) = self.escape_candidates.get(&s.handle) {
                        let escaping = escaping.clone();
                        self.candidates.retain(|c| !escaping.contains(c));
                    }
                }
            }
            IF => {
                for branch in [t.if_then(returned), t.if_else(returned)].into_iter().flatten() {
                    self.evaluate_return(branch);
                }
            }
            BLOCK => {
                let last = self.last_block_statement_or_this(returned);
                if last != returned {
                    self.evaluate_return(last);
                }
            }
            _ => {}
        }
    }

    /// The object declaration of an object literal containing `p` as a member.
    fn object_literal_of(&self, p: NodeId) -> Option<NodeId> {
        let t = self.t;
        t.containing_class_or_object(p).filter(|c| t.kind(*c) == OBJECT_DECLARATION && t.parent(*c).is_some_and(|l| t.kind(l) == OBJECT_LITERAL))
    }

    fn is_declaration_candidate(&self, p: NodeId) -> bool {
        let t = self.t;
        if !t.is_var(p) || t.is_override(p) || (self.ignore_lateinit_var && t.has_modifier(p, LATEINIT_KEYWORD)) {
            return false;
        }
        if t.is_local(p) || t.is_private(p) {
            return true;
        }
        // A property of an anonymous object defined in a declaration.
        self.object_literal_of(p).is_some_and(|o| {
            std::iter::successors(t.parent(o), |x| t.parent(*x)).any(|x| crate::psi::is_declaration(t.kind(x)) && !t.is_local(x))
        })
    }

    fn is_escape_candidate(&self, p: NodeId) -> bool {
        !self.t.is_private(p) && self.object_literal_of(p).is_some()
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/VarCouldBeValSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_non_private_variables, "", r#"var a = 1
internal var b = 2"#, 0);
    typed_case!(reports_private_variables_that_are_never_re_assigned, "", r#"private var a = 1

fun foo() {
    val fizz = "BUZZ"
}"#, 1);
    typed_case!(does_not_report_private_variables_that_are_re_assigned, "", r#"private var a = 1

fun foo() {
    a = 2
}"#, 0);
    typed_case!(does_not_report_private_variables_that_are_re_assigned_inside_an_unknown_type, "", r#"private var a = 1

fun foo() {
    with(UnknownReference) {
        a = 2
    }
}"#, 0);
    typed_case!(reports_private_variables_that_have_the_same_name_as_those_re_assigned_within_a_known_type, "", r#"class MyClass(var a: Int)

private var a = 1
private val myObj = MyClass(1)

fun foo() {
    with(myObj) {
        a = 2
    }
}"#, 1);
    typed_case!(does_not_report_non_private_variables_in_non_private_classes, "", r#"class A {
    var a = 1
    internal var b = 1
}
internal class B {
    var a = 1
    internal var b = 1
}"#, 0);
    typed_case!(does_not_report_non_private_variables_in_non_private_objects, "", r#"object A {
    var a = 1
    internal var b = 1
}
internal object B {
    var a = 1
    internal var b = 1
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned, "", r#"class A {
    private var a = 1

    fun foo() {
        a = 2
    }
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned_in_generic_class_with_receiver, "", r#"class A<T> {
    private var a = 1

    fun foo(): A<T> = apply {
        a = 2
    }
}"#, 0);
    typed_case!(reports_variables_that_are_not_re_assigned, "", r#"class A {
    private var a = 1
}"#, 1);
    typed_case!(does_not_report_variables_that_are_re_assigned_2, "", r#"fun test() {
    var a = 1
    a = 2
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned_with_assignment_operator, "", r#"fun test() {
    var a = 1
    a += 2
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned_with_postfix_operators, "", r#"fun test() {
    var a = 1
    a++
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned_with_infix_operators, "", r#"fun test() {
    var a = 1
    --a
}"#, 0);
    typed_case!(does_not_report_variables_that_are_re_assigned_inside_scope_functions, "", r#"fun test() {
    var a = 1
    a.also {
        a = 2
    }
}"#, 0);
    typed_messages!(reports_variables_that_are_not_re_assigned_but_used_in_expressions, "", r#"fun test() {
    var a = 1
    val b = a + 2
}"#, ["Variable 'a' could be val."]);
    typed_messages!(reports_variables_that_are_not_re_assigned_but_used_in_function_calls, "", r#"fun test() {
    var a = 1
    println(a)
}"#, ["Variable 'a' could be val."]);
    typed_case!(reports_variables_that_are_not_re_assigned_but_shadowed_by_one_that_is, "", r#"fun test() {
    var shadowed = 1
    fun nestedFunction() {
        var shadowed = 2
        shadowed = 3
    }
}"#, 1);
    typed_case!(finds_unused_field_and_local, "", r#"fun createObject() = object {
    private var myVar: String? = null
    fun assign(value: String?) {
        var myVar = value
    }
}"#, 2);
    typed_case_ignored!("resolver gap: the target of `this.x = ...` in an object literal stays unresolved (Named lvalue)", should_not_report_this_prefixed_property, "", r#"fun createObject() = object {
    private var myVar: String? = null
    fun assign(value: String?) {
        this.myVar = value
    }
}"#, 0);
    typed_case_ignored!("resolver gap: the target of `this.x = ...` in an object literal stays unresolved (Named lvalue)", should_report_unused_local_variable, "", r#"fun createObject() = object {
    private var myVar: String? = null
    fun assign(value: String?) {
        var myVar = value
        this.myVar = value
    }
}"#, 1);
    typed_case!(should_report_unassigned_properties, "", r#"fun test() {
    val wrapper = object {
        var test: Boolean = true
    }
}"#, 1);
    typed_case!(should_not_report_assigned_properties, "", r#"fun test() {
    val wrapper = object {
        var test: Boolean = true
    }
    wrapper.test = false
}"#, 0);
    typed_case!(should_not_report_when_a_property_overrides_a_var, "", r#"interface I {
    var optionEnabled: Boolean
}
class Test {
    val test = object : I {
        override var optionEnabled: Boolean = false
    }
}"#, 0);
    typed_case!(should_not_report_assigned_properties_that_have_accessors_that_are_accessed, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(i: Int) {
    val o = object: I {
        override var optionEnabled: Boolean = false
            get() = i == 1
            set(value) { field = i != 1 && value }
    }
    o.optionEnabled = false
}"#, 0);
    typed_case!(does_not_report_when_an_object_initializes_a_variable_directly, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(): I {
    val o = object: I {
        override var optionEnabled: Boolean = false
    }
    return o
}"#, 0);
    typed_case!(does_not_report_an_object_initializing_a_variable_in_an_if_statement, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(i: Int): I? {
    val o = if (i % 2 == 0) {
        object: I {
            override var optionEnabled: Boolean = false
        }
    } else {
        null
    }
    return o
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_assigned_to_a_variable_directly, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(): I {
    val o: I
    o = object: I {
        override var optionEnabled: Boolean = false
    }
    return o
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_assigned_to_a_variable_in_an_if_statement, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(i: Int): I? {
    val o: I?
    o = if (i % 2 == 0) {
        object: I {
            override var optionEnabled: Boolean = false
        }
    } else {
        null
    }
    return o
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_defined_in_a_return_statement_directly, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(): I {
    return object: I {
        override var optionEnabled: Boolean = false
    }
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_when_defined_in_a_return_statement_via_an_if_statement, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(i: Int): I? {
    return if (i % 2 == 0) {
        object: I {
            override var optionEnabled: Boolean = false
        }
    } else {
        null
    }
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_defined_as_a_function_initializer, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test() = object: I {
    override var optionEnabled: Boolean = false
}"#, 0);
    typed_case!(does_not_report_when_an_object_is_defined_as_a_function_initializer_via_an_if_statement, "", r#"interface I {
    var optionEnabled: Boolean
}
fun test(i: Int) = if (i % 2 == 0) {
    object: I {
        override var optionEnabled: Boolean = false
    }
} else null"#, 0);
    typed_case!(reports_uninitialized_lateinit_vars_by_default, "", r#"public class A {
    private lateinit var test: String
}"#, 1);
    typed_case!(does_not_report_uninitialized_lateinit_vars_if_disabled_in_config, "ignoreLateinitVar: true", r#"public class A {
    private lateinit var test: String
}"#, 0);

}
