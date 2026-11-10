// Valid: a local shadows a parameter in a nested scope (a warning only).
package text

fun truncate(text: String, limit: Int): String {
    if (limit < 0) {
        val limit = 0
        return text.take(limit)
    }
    return text.take(limit)
}
