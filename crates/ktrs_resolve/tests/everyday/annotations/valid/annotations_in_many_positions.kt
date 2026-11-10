// Valid: annotations on types, expressions, lambdas, constructors, type parameters and files.
@file:JvmName("Checks")

package validation

@Target(AnnotationTarget.TYPE, AnnotationTarget.EXPRESSION, AnnotationTarget.CONSTRUCTOR, AnnotationTarget.TYPE_PARAMETER,
    AnnotationTarget.LOCAL_VARIABLE, AnnotationTarget.FUNCTION, AnnotationTarget.VALUE_PARAMETER)
@Retention(AnnotationRetention.SOURCE)
annotation class Checked(val reason: String = "")

class Registration @Checked constructor(val name: @Checked String) {
    fun <@Checked T> first(items: List<@Checked("element") T>): T? {
        @Checked val result = items.firstOrNull()
        return (@Checked("returned") result)
    }
}

fun register(@Checked name: String): Registration = Registration(name.trim())

val handler: (String) -> Unit = @Checked { println(it) }
