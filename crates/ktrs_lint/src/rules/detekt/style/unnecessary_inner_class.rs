//! Port of detekt UnnecessaryInnerClass (v2.0.0-alpha.6), Apache-2.0.
use crate::psi::Psi;
use ktrs_syntax::{NodeId, SyntaxTree, kind::SyntaxKind::*};
use ktrs_semantic::Semantic;
use std::collections::HashMap;
crate::simple_typed_rule!(UnnecessaryInnerClass, "UnnecessaryInnerClass", "style", "The 'inner' qualifier is unnecessary.", false, |ctx, sem, _meta| {
    let mut visitor = Visitor { t: ctx.tree, sem, classes: Vec::new(), candidates: HashMap::new(), findings: Vec::new() };
    visitor.visit(NodeId::ROOT);
    for n in visitor.findings {
        ctx.report(n, format!("Class '{}' does not require `inner` keyword.", ctx.tree.name(n).unwrap_or("null")));
    }
});
struct Visitor<'a> { t: &'a SyntaxTree, sem: Semantic<'a>, classes: Vec<NodeId>, candidates: HashMap<NodeId, Vec<NodeId>>, findings: Vec<NodeId> }
impl Visitor<'_> {
    fn visit(&mut self, n: NodeId) {
        let t = self.t;
        if t.kind(n) == CLASS {
            self.classes.push(n);
            if t.is_inner(n) { self.candidates.insert(n, self.classes[..self.classes.len()-1].iter().rev().copied().collect()); }
        }
        // Reference children are visited before the reference itself in detekt.
        for c in t.children(n).filter(|c| !t.kind(*c).is_token()) { self.visit(c); }
        // The target matters only inside a candidate: most files have no inner class, and
        // resolving each of their references is expensive.
        let current = self.classes.last().copied().filter(|c| self.candidates.contains_key(c));
        let target = || match t.kind(n) {
            THIS_EXPRESSION => self.sem.expression_type(n).and_then(|ty| ty.fq_name()),
            REFERENCE_EXPRESSION | OPERATION_REFERENCE | ARRAY_ACCESS_EXPRESSION => self.sem.call(n).and_then(|call| call.dispatch_receiver()).and_then(|ty| ty.fq_name()),
            _ => None,
        };
        if let Some((current, target)) = current.and_then(|c| Some((c, target()?))) {
            if let Some(parents) = self.candidates.get(&current) {
                if let Some(i) = parents.iter().position(|p| self.sem.declaration(*p).is_some_and(|s| s.fq_name() == target)) {
                    let removed = parents[..i].to_vec();
                    self.candidates.remove(&current);
                    for p in removed { self.candidates.remove(&p); }
                }
            }
        }
        if t.kind(n) == CLASS {
            if let Some(parents) = self.candidates.get(&n) {
                if parents.first().is_none_or(|p| !t.is_inner(*p) || self.candidates.contains_key(p)) {
                    self.findings.push(n);
                    self.candidates.remove(&n);
                }
            }
            self.classes.pop();
        }
    }
}

#[cfg(test)]
mod tests {
use crate::typed_case;
typed_case!(case_1_reports_when_an_inner_class_does_not_access_members_of_its_outer_class, "", r###"
            val fileFoo = "FILE_FOO"
            
            class A {
                val foo = "BAR"
            
                fun printFoo() {
                    println(foo)
                }
            
                inner class B {
                    val fizz = "BUZZ"
            
                    fun printFizz() {
                        println(fileFoo)
                        println(fizz)
                    }
                }
            }
        "###, 1);
typed_case!(case_2_as_a_default_argument_for_a_constructor, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B(val fizz: String = foo)
                }
            "###, 0);
typed_case!(case_3_as_a_property_initializer, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B {
                        val fizz = foo
                    }
                }
            "###, 0);
typed_case!(case_4_where_the_outer_class_variable_is_on_the_left, "", r###"
                    class A {
                        var foo = "BAR"
                    
                        inner class B {
                            val fizz = "BUZZ"
                            init {
                                foo = fizz
                            }
                        }
                    }
                "###, 0);
typed_case!(case_5_where_the_outer_class_variable_is_on_the_right, "", r###"
                    class A {
                        val foo = "BAR"
                    
                        inner class B {
                            val fizz: String
                            init {
                                fizz = foo
                            }
                        }
                    }
                "###, 0);
typed_case!(case_6_where_the_outer_class_variable_is_in_a_compound_statement, "", r###"
                    class A {
                        val foo = "BAR"
                    
                        inner class B {
                            val fizz: String
                            init {
                                fizz = "FOO" + foo
                            }
                        }
                    }
                "###, 0);
typed_case!(case_7_where_the_outer_class_variable_is_the_only_expression, "", r###"
                    class A(val foo: Boolean) {
                    
                        inner class B {
                            fun printFoo() {
                                if (foo) {
                                    println("FOO")
                                }
                            }
                        }
                    }
                "###, 0);
typed_case!(case_8_where_the_outer_class_variable_is_on_the_left, "", r###"
                    class A {
                        val foo = "BAR"
                    
                        inner class B {
                            fun printFoo() {
                                if (foo == "BAR") {
                                    println("FOO")
                                }
                            }
                        }
                    }
                "###, 0);
typed_case!(case_9_where_the_outer_class_variable_is_on_the_right, "", r###"
                    class A {
                        val foo = "BAR"
                    
                        inner class B {
                            fun printFoo() {
                                if ("BAR" == foo) {
                                    println("FOO")
                                }
                            }
                        }
                    }
                "###, 0);
typed_case!(case_10_where_the_outer_class_variable_is_in_a_compound_statement, "", r###"
                    class A {
                        val foo = "BAR"
                    
                        inner class B {
                            val fizz = "BUZZ"
                            fun printFoo() {
                                if (fizz == "BUZZ" && foo == "BAR") {
                                    println("FOO")
                                }
                            }
                        }
                    }
                "###, 0);
typed_case!(case_11_as_a_function_initializer, "", r###"
                class A {
                    fun printFoo() {
                        println("FOO")
                    }
                
                    inner class B {
                        fun printFizz() = printFoo()
                    }
                }
            "###, 0);
typed_case!(case_12_as_a_function_call, "", r###"
                class A {
                    fun printFoo() {
                        println("FOO")
                    }
                
                    inner class B {
                        fun printFizz() {
                            printFoo()
                        }
                    }
                }
            "###, 0);
typed_case!(case_13_as_a_function_argument, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B {
                        fun printFizz() {
                            println(foo)
                        }
                    }
                }
            "###, 0);
typed_case!(case_14_as_a_default_value_in_a_function_signature, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B {
                        fun printFizz(fizzVal: String = foo) {
                            println(fizzVal)
                        }
                    }
                }
            "###, 0);
typed_case!(case_15_as_a_safe_qualified_expression, "", r###"
                class A {
                    var foo: String? = null
                
                    inner class B {
                        fun fooLength() {
                            foo?.length
                        }
                    }
                }
            "###, 0);
typed_case!(case_16_to_call_a_function_of_the_member, "", r###"
                class FooClass {
                    fun printFoo() {
                        println("FOO")
                    }
                }
                
                class A {
                    val foo = FooClass()
                
                    inner class B {
                        fun printFizz() {
                            foo.printFoo()
                        }
                    }
                }
            "###, 0);
typed_case!(case_17_to_call_a_function_type_variable_of_the_member, "", r###"
                class A {
                    val foo: () -> Unit = {}
                
                    inner class B {
                        fun bar() {
                            foo()
                        }
                    }
                }
            "###, 0);
typed_case!(case_18_when_the_innermost_class_refers_a_inner_class_and_the_inner_class_refers_the_outermost_class, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B {
                        val fizz = foo
                        inner class C {
                            fun printFoo() {
                                println(fizz)
                            }
                        }
                    }
                }
            "###, 0);
typed_case!(case_19_when_the_innermost_class_refers_the_outermost_class, "", r###"
                class A {
                    val foo = "BAR"
                
                    inner class B {
                        inner class C {
                            fun printFoo() {
                                println(foo)
                            }
                        }
                    }
                }
            "###, 0);
typed_case!(case_20_when_the_innermost_class_refers_the_outermost_class_via_a_labeled_expression, "", r###"
                class A {
                    inner class B {
                        inner class C {
                            fun outer(): A {
                                return this@A
                            }
                        }
                    }
                }
            "###, 0);
typed_case!(case_21_does_not_report_anonymous_inner_classes, "", r###"
            interface FooInterface {
                fun doFoo()
            }
            
            class Foo {
                fun runFoo(fi: FooInterface) {
                    fi.doFoo()
                }
            
                fun run() {
                    runFoo(object : FooInterface {
                        override fun doFoo() {
                            println("FOO")
                        }
                    })
                }
            }
        "###, 0);
typed_case!(case_22_does_not_report_labeled_expressions_to_outer_class, "", r###"
            class A {
                inner class B {
                    fun outer(): A {
                        return this@A
                    }
                }
            }
        "###, 0);
typed_case!(case_23_reports_irrelevant_labeled_expressions, "", r###"
            class A {
                inner class B {
                    fun inner() {
                        return Unit.apply { this@B }
                    }
                }
            }
        "###, 1);
typed_case!(case_24_reports_when_an_inner_class_has_this_references, "", r###"
            class A {
                inner class B {
                    fun foo() {
                        this
                    }
                }
            }
        "###, 1);
typed_case!(case_25_7598_does_not_report_inner_using_class_param_in_instance_variable, "", r###"
            class A(val input: Int) {
               inner class B() {
                  val c = C()
               }
            
               inner class C() {
                  val processedInput = input + 1
               }
            }
        "###, 0);
typed_case!(case_26_7598_does_not_report_inner_using_class_param_in_init_block, "", r###"
            class A(val input: Int) {
                inner class B() {
                    val c = C()
                }
        
                inner class C() {
                    init {
                        val processedInput = input + 1
                    }
                }
            }
        "###, 0);
typed_case!(case_27_reports_with_nested_empty_classes, "", r###"
                class A {
                    inner class B {
                        inner class C
                    }
                }
            "###, 2);
typed_case!(case_28_reports_when_only_outer_ctor_is_used, "", r###"
                class A {
                    inner class B {
                        val a = A()
                    }
                }
            "###, 1);
typed_case!(case_29_does_not_report_when_inner_class_refers_other_inner_class_which_is_required, "", r###"
                class A {
                    val foo = "BAR"
                    inner class B {
                        val c = C()
                    }
    
                    inner class C(val fizz: String = foo)
                }
            "###, 0);
typed_case!(case_30_does_not_report_when_inner_class_refers_other_inner_class_in_init_block, "", r###"
                class A {
                    val foo = "BAR"
                    inner class B {
                        init {
                            val c = C()
                        }
                    }
    
                    inner class C(val fizz: String = foo)
                }
            "###, 0);
typed_case!(case_31_does_not_report_when_inner_class_which_refers_other_inner_class_c_which_refers_inner_class_d_which_is_required, "", r###"
                class A {
                    val foo = "BAR"
                    inner class B {
                        val c = C()
                    }
    
                    inner class C {
                        val d = D()
                    }
    
                    inner class D(val fizz: String = foo)
                }
            "###, 0);
typed_case!(case_32_does_not_report_when_inner_class_refers_empty_inner_class, "", r###"
                class A {
                    val foo = "BAR"
                    inner class B {
                        val c = C()
                    }
    
                    inner class C
                }
            "###, 1);
typed_case!(case_33_does_report_when_nested_usage_of_inner_class_for_not_required_grand_parent_inner_class, "", r###"
                class A {
                    // this inner is not required as C and D can be internally access the each other
                    // constructors
                    inner class B {
                        inner class C {
                            val d = D()
                        }
    
                        inner class D {
                            val c = C()
                        }
                    }
                }
            "###, 1);
typed_case!(case_34_8927_does_not_inner_class_report_when_it_s_parent_is_inner_class, "", r###"
            class A {
                fun computeExpensive(className: String) = className + "_1"
                // this inner class is required due to the usage of computeExpensive()
                inner class B {
                    val bName by lazy { computeExpensive(B::class.java.name) }
                    init {
                        print(bName)
                    }
                    // if parent is inner then below class should be inner
                    inner class C {
                        val d = 9
                    }
                }
            }
        "###, 0);
}
