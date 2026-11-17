// Valid with warnings: `java.lang.String` and `java.lang.Integer` are inferred (as flexible types) for the type parameter of a Java generic method from their class literals.
package report

import legacy.Row

fun describe(row: Row): String {
    val title = row.get(1, java.lang.String::class.java)
    val count = row.get(2, java.lang.Integer::class.java)
    val plain = row.get(3, String::class.java)
    return "$title $count $plain"
}
