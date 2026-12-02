// The function now returns a Sequence, which has no index operator.
package lines

fun nonBlank(text: String): Sequence<String> = text.lineSequence().filter { it.isNotBlank() }

fun firstLine(text: String): String = nonBlank(text)[0]
