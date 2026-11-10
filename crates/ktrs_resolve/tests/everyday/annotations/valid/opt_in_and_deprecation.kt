// Valid: an opt-in API used with @OptIn and by propagation; a deprecated function is only a warning.
package experimental

@RequiresOptIn(message = "This API may change.", level = RequiresOptIn.Level.ERROR)
annotation class ExperimentalSearch

@ExperimentalSearch
fun fuzzySearch(query: String): List<String> = listOf(query)

@OptIn(ExperimentalSearch::class)
fun search(query: String): List<String> = fuzzySearch(query)

@ExperimentalSearch
fun searchAll(queries: List<String>): List<String> = queries.flatMap { fuzzySearch(it) }

@Deprecated("Use search", ReplaceWith("search(query)"))
fun find(query: String): List<String> = search(query)

fun legacy(query: String): List<String> = find(query)
