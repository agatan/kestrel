// A typo in the name of a named argument of a stdlib function.
package report

fun csv(values: List<Int>): String = values.joinToString(seperator = ";")
