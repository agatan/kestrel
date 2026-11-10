// Valid: a spread in a named vararg argument is redundant, which is only a warning.
package tags

fun tagged(vararg tags: String): Int = tags.size

val spread = tagged(*arrayOf("a", "b"))
val named = tagged(tags = *arrayOf("a"))
val plain = tagged(tags = arrayOf("a"))
