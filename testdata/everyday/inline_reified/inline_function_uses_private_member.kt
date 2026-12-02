// A public inline function is copied into its callers and cannot use private members.
package timing

class Stopwatch {
    private var total = 0L

    private fun record(nanos: Long) {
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
}
