// `@PublishedApi` is meant for internal members used by public inline functions; this one was made private.
package timing

class Stopwatch {
    var total = 0L

    @PublishedApi
    private fun record(nanos: Long) {
        total += nanos
    }

    inline fun measure(block: () -> Unit) {
        val start = System.nanoTime()
        block()
        record(System.nanoTime() - start)
    }
}
