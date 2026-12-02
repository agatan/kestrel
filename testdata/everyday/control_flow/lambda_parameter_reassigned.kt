// `it` is a parameter and cannot be assigned.
package normalize

fun clamp(values: MutableList<Int>, max: Int) {
    values.forEach {
        if (it > max) it = max
    }
}
