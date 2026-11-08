//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ObjectLiteralToLambda.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_semantic::{ReceiverOwner, Semantic, Symbol, Type};
use ktrs_syntax::{NodeId, SyntaxTree};

crate::simple_typed_rule!(ObjectLiteralToLambda, "ObjectLiteralToLambda", "style", "Report object literals that can be changed to lambdas.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    for &literal in ctx.nodes(OBJECT_LITERAL) {
        let Some(declaration) = t.first_child_of_kind(literal, OBJECT_DECLARATION) else { continue };
        if t.name(declaration).is_some() {
            continue;
        }
        let Some(object) = sem.declaration(declaration).or_else(|| sem.declaration(literal)) else { continue };
        let supertypes = object.supertypes();
        let [supertype] = &supertypes[..] else { continue };
        if !is_functional_interface(*supertype) {
            continue;
        }
        if has_convertible_method(t, sem, declaration, object) {
            ctx.report(literal, meta.description);
        }
    }
});

/// `KaType.isFunctionalInterface`: a `fun interface`, or a Java interface with a single abstract
/// method.
fn is_functional_interface(ty: Type<'_>) -> bool {
    let Some(class) = ty.class_symbol() else { return false };
    let info = class.info();
    if info.kind != ktrs_semantic::SymbolKind::Interface {
        return false;
    }
    if info.modifiers.is_fun_interface {
        return true;
    }
    if !matches!(info.origin, ktrs_semantic::SymbolOrigin::JavaLibrary | ktrs_semantic::SymbolOrigin::JavaSource) {
        return false;
    }
    let abstract_members: Vec<_> = class.member_scope_callables().into_iter().filter(|m| m.info().modality == ktrs_semantic::Modality::Abstract).collect();
    abstract_members.len() == 1 && abstract_members[0].kind() == ktrs_semantic::SymbolKind::Function
}

fn is_object(sem: Semantic<'_>, ty: Option<Type<'_>>, object: Symbol<'_>) -> bool {
    let _ = sem;
    ty.and_then(|t| t.class_symbol()).is_some_and(|c| c == object)
}

/// `containsMethodOf(declaration)`: a `this` of the object or a call on it.
fn contains_method_of(t: &SyntaxTree, sem: Semantic<'_>, body: NodeId, object: Symbol<'_>) -> bool {
    std::iter::once(body).chain(t.descendants(body)).any(|e| {
        if t.kind(e) == THIS_EXPRESSION && (sem.this_owner(e) == Some(ReceiverOwner::Class(object.handle)) || is_object(sem, sem.expression_type(e), object)) {
            return true;
        }
        if !crate::psi::is_expression(t.kind(e)) {
            return false;
        }
        sem.call(e).is_some_and(|c| {
            c.implicit_receiver() == Some(ReceiverOwner::Class(object.handle)) || is_object(sem, c.dispatch_receiver(), object) || is_object(sem, c.extension_receiver(), object)
        })
    })
}

/// `hasConvertibleMethod()`: a single overriding function that does not use the object.
fn has_convertible_method(t: &SyntaxTree, sem: Semantic<'_>, declaration: NodeId, object: Symbol<'_>) -> bool {
    let declarations: Vec<NodeId> = t.class_body(declaration).map(|b| t.children(b).filter(|c| crate::psi::is_declaration(t.kind(*c))).collect()).unwrap_or_default();
    let [function] = declarations[..] else { return false };
    if t.kind(function) != FUN {
        return false;
    }
    let Some(body) = t.body_expression(function) else { return false };
    t.is_override(function) && !contains_method_of(t, sem, body, object)
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ObjectLiteralToLambdaSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(is_property, "", r#"fun interface Sam {
    fun foo()
}
val a = object : Sam {
    override fun foo() {
    }
}"#, 1);
    typed_case!(is_in_function, "", r#"fun interface Sam {
    fun foo()
}
fun bar() {
    object : Sam {
        override fun foo() {
        }
    }
}"#, 1);
    typed_case!(is_in_init, "", r#"fun interface Sam {
    fun foo()
}
object B {
    init {
        object : Sam {
            override fun foo() {
            }
        }
    }
}"#, 1);
    typed_case!(is_generic, "", r#"fun interface Sam<T> {
    fun foo(): T
}
val a = object : Sam<Int> {
    override fun foo(): Int {
        return 1
    }
}"#, 1);
    typed_case!(has_other_default_method, "", r#"fun interface Sam {
    fun foo()
    fun bar() {}
}
val a = object : Sam {
    override fun foo() {
    }
}"#, 1);
    typed_case!(nested_declaration, "", r#"interface First {
    fun foo()
}
fun interface Second: First

fun bar() {
    object : Second {
        override fun foo(){
        }
    }
}"#, 1);
    typed_case!(expression_body_syntax, "", r#"fun interface Sam {
    fun foo(): Int
}
val a = object : Sam {
    override fun foo() = 3
}"#, 1);
    typed_case!(is_empty_interface, "", r#"interface Sam
val a = object : Sam {}"#, 0);
    typed_case!(is_empty_interface_and_has_own_function, "", r#"interface Sam
val a = object : Sam {
    fun foo() {
    }
}"#, 0);
    typed_case!(is_single_property_interface, "", r#"interface Sam {
    val foo: Int
}
val a = object : Sam {
    override val foo = 1
}"#, 0);
    typed_case!(is_empty_interface_and_has_own_property, "", r#"interface Sam
val a = object : Sam {
    val b = 1
}"#, 0);
    typed_case!(is_not_fun_interface, "", r#"interface Sam {
    fun foo()
}
val a = object : Sam {
    override fun foo() {
    }
}"#, 0);
    typed_case!(is_not_interface, "", r#"abstract class Something {
    abstract fun foo()
}
val a = object : Something() {
    override fun foo() {
    }
}"#, 0);
    typed_case!(has_multi_implement, "", r#"fun interface First {
    fun foo()
}
interface Second

val a: First = object : First, Second {
    override fun foo() {
    }
}"#, 0);
    typed_case!(has_complex_implement, "", r#"abstract class First {
    abstract fun foo()
}
fun interface Second {
    fun foo()
}

val a: First = object : First(), Second {
    override fun foo() {
    }
}"#, 0);
    typed_case!(has_more_than_one_method, "", r#"fun interface Sam {
    fun foo()
}
val a = object : Sam {
    override fun foo() {
    }
    fun bar() {
    }
}"#, 0);
    typed_case!(has_property, "", r#"fun interface Sam {
    fun foo()
}
val a = object : Sam {
    private var bar = 0
    override fun foo() {
    }
}"#, 0);
    typed_case!(has_init, "", r#"fun interface Sam {
    fun foo()
}
val a = object : Sam {
    init {
    }
    override fun foo() {
    }
}"#, 0);
    typed_case!(is_convertible, "", r#"val a = object : Runnable {
    override fun run(){
    }
}"#, 1);
    typed_case!(is_convertible_callable_generic, "", r#"import java.util.concurrent.Callable
val a = object : Callable<Int> {
    override fun call(): Int {
        return 1
    }
}"#, 1);
    typed_case!(empty_interface, "", r#"import java.util.EventListener
val a = object : EventListener {
    fun foo() {
    }
}"#, 0);
    typed_case!(is_convertible_enumeration_generic, "", r#"import java.util.Enumeration
val a = object : Enumeration<Int> {
    override fun hasMoreElements(): Boolean {
        return true
    }

    override fun nextElement(): Int {
        return 1
    }
}"#, 0);
    typed_case!(call_this, "", r#"fun interface Sam {
    fun foo()
}

fun aa() {
    object : Sam {
        override fun foo() {
            this
        }
    }
}"#, 0);
    typed_case!(use_this, "", r#"fun interface Sam {
    fun foo()
}

fun Sam.bar() {}

fun aa() {
    object : Sam {
        override fun foo() {
            bar()
        }
    }
}"#, 0);
    typed_case!(use_class_method, "", r#"fun interface Sam {
    fun foo()
}

fun aa() {
    object : Sam {
        override fun foo() {
            hashCode()
        }
    }
}"#, 0);
    typed_case!(call_this_inside_nested_object, "", r#"fun interface Sam {
    fun foo()
}

fun aa() {
    object : Sam {
        override fun foo() {
            object : Sam {
                override fun foo() {
                    this
                }
            }
        }
    }
}"#, 1);
    typed_case!(call_labeled_this, "", r#"fun interface Sam {
    fun foo()
}

class Target {
    init {
        object : Sam {
            override fun foo() {
                this@Target
            }
        }
    }
}"#, 1);
    typed_case!(recursive_call, "", r#"fun interface Sam {
    fun foo()
}

fun a() {
    object : Sam {
        override fun foo() {
            foo()
        }
    }
}"#, 0);
    typed_case!(anonymous_objects_are_always_newly_created_but_lambdas_are_singletons_so_they_have_the_same_reference, "", r#"fun interface Sam {
    fun foo()
}

fun newObject() = object : Sam {
    override fun foo() {
    }
}

fun lambda() = Sam {}

val a = newObject() === newObject() // false
val b = lambda() === lambda() // true"#, 1);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.fromjava); the test harness has no Java source modules", has_other_default_methods, "", r#"import com.example.fromjava.SamWithDefaultMethods

fun main() {
    val x = object : SamWithDefaultMethods {
        override fun foo() {
            println()
        }
    }
}"#, 1);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.fromjava); the test harness has no Java source modules", has_only_default_methods, "", r#"import com.example.fromjava.OnlyDefaultMethods

fun main() {
    val x = object : OnlyDefaultMethods {
    }
}"#, 0);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.fromjava); the test harness has no Java source modules", implements_a_default_method, "", r#"import com.example.fromjava.OnlyDefaultMethods

fun main() {
    val x = object : OnlyDefaultMethods {
        override fun foo() {
            println()
        }
    }
}"#, 0);

}
