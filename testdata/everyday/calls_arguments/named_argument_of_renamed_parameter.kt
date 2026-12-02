// The parameter `timeout` was renamed to `timeoutMillis`.
package http

class HttpClient {
    fun get(url: String, timeoutMillis: Long = 5_000, retries: Int = 0): String = "$url $timeoutMillis $retries"
}

fun fetchStatus(client: HttpClient): String = client.get("https://example.org/status", timeout = 1_000)
