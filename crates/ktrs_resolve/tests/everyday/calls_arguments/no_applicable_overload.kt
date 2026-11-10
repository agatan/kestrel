// None of the overloads accepts a Double.
package formatting

fun format(value: Int): String = value.toString()
fun format(value: String): String = "\"$value\""
fun format(value: Boolean): String = if (value) "yes" else "no"

fun price(): String = format(9.99)
