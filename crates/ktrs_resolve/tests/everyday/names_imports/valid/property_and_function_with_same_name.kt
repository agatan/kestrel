// Valid: a property and a function may share a name; so may a local and a member.
package metrics

class Gauge(private val samples: List<Double>) {
    val average: Double get() = if (samples.isEmpty()) 0.0 else samples.sum() / samples.size

    fun average(last: Int): Double = samples.takeLast(last).average()

    fun report(): String {
        val samples = samples.size
        return "$samples samples, avg $average, recent ${average(3)}"
    }
}
