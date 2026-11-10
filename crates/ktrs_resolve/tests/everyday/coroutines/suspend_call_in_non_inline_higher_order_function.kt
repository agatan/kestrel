// `retry` is not inline and takes an ordinary lambda, so its block cannot suspend.
package resilience

fun <T> retry(times: Int, block: () -> T): T {
    repeat(times - 1) {
        try { return block() } catch (e: IllegalStateException) { println(e.message) }
    }
    return block()
}

suspend fun fetch(url: String): String = url

suspend fun fetchWithRetry(url: String): String = retry(3) { fetch(url) }
