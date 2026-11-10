// Valid: the lambda of an inline stdlib function runs in place; the local `var` is still smart cast.
package search

fun longest(words: List<String>): Int {
    var best: String? = null
    words.forEach { if (best == null || it.length > best.length) best = it }
    return best?.length ?: 0
}
