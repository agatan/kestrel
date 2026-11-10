// The right-hand side of the addition was cut away.
package metrics

class Counter {
    private var hits = 0
    private var misses = 0

    fun ratio(): Double {
        val total = hits +
        return if (total == 0) 0.0 else hits.toDouble() / total
    }
}
