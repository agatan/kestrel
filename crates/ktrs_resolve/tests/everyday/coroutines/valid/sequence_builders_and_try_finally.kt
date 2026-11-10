// Valid: yield in a sequence builder; suspend calls in try, catch and finally.
package streams

suspend fun delay(millis: Long) {}

fun ticks(limit: Int): Sequence<Int> = sequence {
    var tick = 0
    while (tick < limit) {
        yield(tick++)
    }
    yieldAll(listOf(-1, -2))
}

suspend fun guarded(): Int {
    try {
        delay(1)
        return 1
    } catch (e: IllegalStateException) {
        delay(2)
        return 2
    } finally {
        delay(3)
    }
}
