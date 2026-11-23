// Mistake: a callable reference to the SAM constructor of a Java interface, and a fun interface member named like the JVM delegate accessor.
fun interface Validator {
    val functionDelegate: Any? get() = null

    fun validate(input: String): Boolean
}

val makeRunnable = ::Runnable
