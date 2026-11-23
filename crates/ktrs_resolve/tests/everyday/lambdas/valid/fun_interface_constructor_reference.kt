// Valid look-alike: a reference to the constructor of a Kotlin fun interface, and a SAM constructor call of a Java interface.
fun interface Validator {
    val delegate: Any? get() = null

    fun validate(input: String): Boolean
}

val makeValidator = ::Validator

val task = Runnable { }

fun check(input: String): Boolean = makeValidator { it.isNotEmpty() }.validate(input)
