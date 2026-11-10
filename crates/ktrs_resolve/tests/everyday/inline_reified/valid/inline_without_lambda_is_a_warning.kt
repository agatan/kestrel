// Valid: an inline function without function-typed parameters is only a warning.
package math

inline fun square(value: Int): Int = value * value

inline fun <reified T> nameOf(): String = T::class.java.simpleName

inline fun twice(block: () -> Unit) {
    block()
    block()
}
