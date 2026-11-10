// Valid: a local `var` checked and used in the same iteration, not captured by a lambda.
package search

fun longest(words: List<String>): Int {
    var best: String? = null
    for (word in words) {
        if (best == null || word.length > best.length) best = word
    }
    return best?.length ?: 0
}
