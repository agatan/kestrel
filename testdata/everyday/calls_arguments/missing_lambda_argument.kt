// The action of `retry` was never passed.
package resilience

fun <T> retry(times: Int, action: () -> T): T {
    var last: Throwable? = null
    repeat(times) {
        try { return action() } catch (e: Exception) { last = e }
    }
    throw IllegalStateException(last)
}

fun load(): String = retry(3)
