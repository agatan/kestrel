// Without an expected type the parameter of the lambda needs a type.
package operations

val increment = { x -> x + 1 }

fun apply(value: Int): Int = increment(value)
