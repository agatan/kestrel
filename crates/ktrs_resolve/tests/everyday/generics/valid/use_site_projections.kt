// Valid: reading from `out` and star projections, writing to `in` projections.
package numbers

fun sum(values: MutableList<out Number>): Double = values.sumOf { it.toDouble() }

fun size(buffer: MutableList<*>): Int = buffer.size + (if (buffer.firstOrNull() == null) 0 else 1)

fun fill(target: MutableList<in Int>) {
    target.add(1)
}

fun copy(from: Array<out Any>, to: Array<in Any>) {
    for (i in from.indices) to[i] = from[i]
}

fun demo(): Double {
    val ints = mutableListOf(1, 2)
    val anys = mutableListOf<Any>()
    fill(ints)
    fill(anys)
    return sum(ints) + size(anys)
}
