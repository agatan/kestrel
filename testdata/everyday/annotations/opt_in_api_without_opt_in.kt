// The API requires an explicit opt-in.
package experimental

@RequiresOptIn(message = "This API may change.")
annotation class ExperimentalSearch

@ExperimentalSearch
fun fuzzySearch(query: String): List<String> = listOf(query)

fun search(query: String): List<String> = fuzzySearch(query)
