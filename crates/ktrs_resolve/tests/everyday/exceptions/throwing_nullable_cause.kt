// `cause` is nullable and cannot be thrown without a check.
package unwrapping

fun unwrap(error: RuntimeException): Nothing {
    throw error.cause
}
