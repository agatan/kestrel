// Valid: named arguments in any order, defaults skipped, named arguments in their own position.
package http

class HttpClient {
    fun get(url: String, timeoutMillis: Long = 5_000, retries: Int = 0, headers: Map<String, String> = emptyMap()): String =
        "$url $timeoutMillis $retries $headers"
}

fun calls(client: HttpClient): List<String> = listOf(
    client.get("a"),
    client.get("a", retries = 2),
    client.get(retries = 1, url = "a", timeoutMillis = 10),
    client.get(url = "a", 100, retries = 3),
    client.get("a", headers = mapOf("Accept" to "*/*")),
)
