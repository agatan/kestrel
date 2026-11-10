// Function parameters are read-only.
package text

fun truncate(text: String, limit: Int): String {
    if (limit < 0) {
        limit = 0
    }
    return text.take(limit)
}
