// The function type has no receiver; it cannot be called as an extension.
package formatting

fun format(value: Int, formatter: (Int) -> String): String = value.formatter()
