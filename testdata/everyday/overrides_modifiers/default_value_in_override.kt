// An override cannot declare default values of its own.
package search

interface Search {
    fun find(query: String, limit: Int = 10): List<String>
}

class PrefixSearch(private val words: List<String>) : Search {
    override fun find(query: String, limit: Int = 20): List<String> = words.filter { it.startsWith(query) }.take(limit)
}
