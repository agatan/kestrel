// The anonymous function declares Int and returns a String.
package mapping

fun labels(values: List<Int>): List<Int> = values.map(fun(value: Int): Int { return "#$value" })
