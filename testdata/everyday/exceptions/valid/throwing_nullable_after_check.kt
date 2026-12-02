// Valid: a nullable Throwable thrown after a null check or with a fallback.
package unwrapping

fun unwrap(error: RuntimeException): Nothing {
    val cause = error.cause
    if (cause != null) throw cause
    throw error.cause ?: error
}
