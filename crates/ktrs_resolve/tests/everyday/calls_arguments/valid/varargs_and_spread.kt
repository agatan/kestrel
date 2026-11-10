// Valid: spread of an array with further elements, empty varargs, named array for a vararg.
package tags

fun tagged(title: String, vararg tags: String): String = title + tags.joinToString(" ")

fun posts(extra: List<String>, fixed: Array<String>): List<String> = listOf(
    tagged("a"),
    tagged("b", "x", "y"),
    tagged("c", *fixed),
    tagged("d", "first", *extra.toTypedArray(), "last"),
    tagged(title = "e", tags = fixed),
    tagged(tags = arrayOf("x"), title = "f"),
)

fun numbers(vararg values: Int): Int = values.sum()

val total = numbers(1, 2, *intArrayOf(3, 4))
