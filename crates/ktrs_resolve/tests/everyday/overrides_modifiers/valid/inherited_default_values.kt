// Valid: an override inherits default values and may rename nothing.
package search

interface Search {
    fun find(query: String, limit: Int = 10): List<String>
}

class PrefixSearch(private val words: List<String>) : Search {
    override fun find(query: String, limit: Int): List<String> = words.filter { it.startsWith(query) }.take(limit)
}

val hits = PrefixSearch(listOf("alpha", "alps")).find("al")
