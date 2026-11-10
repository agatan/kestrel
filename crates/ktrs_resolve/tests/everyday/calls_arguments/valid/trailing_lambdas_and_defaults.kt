// Valid: a trailing lambda after skipped defaults, a lambda in parentheses, a function reference.
package resilience

fun <T> retry(times: Int = 3, delayMillis: Long = 0, action: () -> T): T {
    require(times > 0 && delayMillis >= 0)
    return action()
}

fun load(): String = "data"

val a = retry { load() }
val b = retry(5) { load() }
val c = retry(action = ::load)
val d = retry(2, 10, { load() })
val e = retry(delayMillis = 5) { 42 }
