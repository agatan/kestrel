// Valid: `when` with a null branch smart casts the other branches.
package payload

fun describe(value: Any?): String = when (value) {
    null -> "nothing"
    is String -> value.ifEmpty { "empty" }
    is Collection<*> -> "${value.size} items"
    else -> value.toString()
}

fun length(text: String?): Int = when {
    text == null -> 0
    text.isBlank() -> 1
    else -> text.length
}
