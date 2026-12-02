// Valid: List<Int> is a List<Number>; a MutableList is a List; Nothing fits everywhere.
package stats

fun sum(values: List<Number>): Double = values.sumOf { it.toDouble() }

fun total(): Double {
    val ints: List<Int> = mutableListOf(1, 2, 3)
    val anything: Collection<Any> = ints
    val none: List<String> = emptyList()
    return sum(ints) + anything.size + none.size
}

fun required(values: Map<String, Int>, key: String): Int = values[key] ?: error("missing $key")
