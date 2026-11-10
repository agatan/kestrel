// A List is passed to a vararg parameter without conversion and spread.
package tags

fun tagged(title: String, vararg tags: String): String = title + tags.joinToString(prefix = " #", separator = " #")

fun post(title: String, tags: List<String>): String = tagged(title, tags)
