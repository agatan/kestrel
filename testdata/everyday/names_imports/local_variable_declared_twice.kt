// A second `val result` in the same scope.
package math

fun mean(values: List<Double>): Double {
    val result = values.sum()
    val result = result / values.size
    return result
}
