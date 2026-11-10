// Inside `sequence { }` only the builder's own suspend functions may be called.
package streams

suspend fun delay(millis: Long) {}

fun ticks(): Sequence<Int> = sequence {
    var tick = 0
    while (true) {
        delay(100)
        yield(tick++)
    }
}
