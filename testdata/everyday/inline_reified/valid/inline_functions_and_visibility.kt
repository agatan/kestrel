// Valid: internal members via @PublishedApi, private inline functions, inline properties without state.
package timing

class Stopwatch {
    @PublishedApi
    internal var total = 0L

    private var laps = 0

    inline fun <T> measure(block: () -> T): T {
        val start = System.nanoTime()
        val result = block()
        total += System.nanoTime() - start
        return result
    }

    private inline fun lap(block: () -> Unit) {
        laps++
        block()
    }

    fun twoLaps() {
        lap { lap { println(laps) } }
    }

    inline val seconds: Double get() = total / 1e9
}

@PublishedApi
internal fun log(message: String) = println(message)

inline fun traced(name: String, block: () -> Unit) {
    log("-> $name")
    block()
}
