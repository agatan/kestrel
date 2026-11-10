// The last call of a chain was removed, the dot is still there.
package search

data class Hit(val title: String, val score: Double)

fun topTitles(hits: List<Hit>): List<String> {
    val titles = hits.filter { it.score > 0.5 }.sortedByDescending { it.score }.
    return titles
}
