//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ObjectExtendsThrowable.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(ObjectExtendsThrowable, "ObjectExtendsThrowable", "exceptions", "An `object` should not extend any type of Throwable. Throwables are stateful and should be instantiated only when needed for when a specific error occurs. An `object`, being a singleton, that extends any type of Throwable consequently introduces a global singleton exception whose instance may be inadvertently reused from multiple places, thus introducing shared mutable state.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &o in ctx.nodes(OBJECT_DECLARATION) {
        if t.parent(o).is_some_and(|p| t.kind(p) == OBJECT_LITERAL) {
            continue;
        }
        let throwable = sem.declaration(o).is_some_and(|s| s.supertypes().into_iter().any(|ty| ty.is_subtype_of("kotlin.Throwable")));
        if throwable {
            let name = t.name(o).unwrap_or("<no name provided>");
            ctx.report(o, format!("{name} should be a class instead of an object because it is a subtype of Throwable."));
        }
    }
});

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ObjectExtendsThrowableSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_top_level_objects_that_extend_throwable, "", r#"object BanException : Throwable()
object AuthException : RuntimeException()
object ReportedException : Exception()
object FatalException : Error()"#, 4);
    typed_case!(reports_object_subtype_of_sealed_class_that_extends_throwable, "", r#"sealed class DomainException : RuntimeException() {
    data class Exception1(val prop1: String, val prop2: Boolean) : DomainException()
    class Exception2 : DomainException()
    object Exception3 : DomainException()
}"#, 1);
    typed_case!(reports_object_that_extends_custom_exception, "", r#"object ObjectCustomException : CustomException("singleton custom exception")

open class CustomException(message: String) : RuntimeException(message)"#, 1);
    typed_case!(reports_companion_objects_that_extend_throwable, "", r#"class Test1 {
    companion object : Throwable() {
        const val NAME = "Test 1"
    }
}

class Test2 {
    companion object : Exception() {
        const val NAME = "Test 2"
    }
}

class Test3 {
    companion object Named : Error() {
        const val NAME = "Test 3"
    }
}

class Test4 {
    companion object Named : RuntimeException() {
        const val NAME = "Test 4"
    }
}"#, 4);
    typed_case!(does_not_report_objects_that_do_not_extend_throwable, "", r#"object BanException
object AuthException : CustomException(message = "Authentication failed!")

sealed class DomainException {
    object Exception1 : DomainException()
    object Exception2 : DomainException()
    object Exception3 : DomainException()
}

open class CustomException(message: String)"#, 0);
    typed_case!(does_not_report_companion_objects_that_do_not_extend_throwable, "", r#"class Test1 {
    companion object {
        const val NAME = "Test 1"
    }
}

class Test2 {
    companion object Named {
        const val NAME = "Test 3"
    }
}"#, 0);
    typed_case!(does_not_report_non_objects_that_do_extend_throwable, "", r#"class BanException : Throwable()
data class AuthException(val code: Int) : RuntimeException()
class ReportedException : Exception()
class FatalException : Error()
class ObjectCustomException : CustomException("singleton custom exception")

sealed class DomainException : RuntimeException() {
    data class Exception1(val prop1: String, val prop2: Boolean) : DomainException()
    class Exception2 : DomainException()
    class Exception3 : DomainException()
}

open class CustomException(message: String)"#, 0);
    typed_case!(does_not_report_an_anonymous_object_that_extends_throwable, "", r#"val exception = object : AbstractCustomException() {}

abstract class AbstractCustomException : RuntimeException()"#, 0);

}
