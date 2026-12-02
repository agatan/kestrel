// Only one parameter may be vararg.
package query

fun select(vararg columns: String, vararg conditions: String): String =
    "select ${columns.joinToString()} where ${conditions.joinToString(" and ")}"
