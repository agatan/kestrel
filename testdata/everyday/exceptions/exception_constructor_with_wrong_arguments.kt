// No constructor of IllegalStateException takes a message and a number.
package states

fun fail(state: String, code: Int): Nothing {
    throw IllegalStateException("unexpected state $state", code)
}
