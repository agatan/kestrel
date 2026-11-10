// Valid: public inline functions that use public and @PublishedApi members; private inline ones using private state.
package timing

class Stopwatch {
    var total = 0L
    private var laps = 0

    @PublishedApi
    internal fun record(nanos: Long) {
        total += nanos
    }

    inline fun <T> measure(block: () -> T): T {
        val start = System.nanoTime()
        try {
            return block()
        } finally {
            record(System.nanoTime() - start)
        }
    }

    private inline fun counted(block: () -> Unit) {
        laps++
        block()
    }

    internal inline fun <T> internalMeasure(block: () -> T): T {
        counted { }
        return block()
    }

    fun lapCount(): Int {
        counted { println(laps) }
        return laps
    }
}

inline fun <reified T> Iterable<*>.countOf(): Int = count { it is T }

inline fun <T> Iterable<T>.sumOfLengths(crossinline text: (T) -> String): Int {
    val lengths = map { text(it).length }
    return lengths.sum()
}

inline fun repeatUntil(limit: Int, action: (Int) -> Boolean) {
    for (i in 0 until limit) if (action(i)) return
}
