// A function declared like a property: the parameter list is missing.
package clock

class Stopwatch {
    private var startedAt = 0L

    fun start {
        startedAt = System.nanoTime()
    }

    fun elapsedMillis(): Long = (System.nanoTime() - startedAt) / 1_000_000
}
