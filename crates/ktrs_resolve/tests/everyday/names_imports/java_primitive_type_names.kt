// `int`, `long` and `boolean` are not Kotlin types.
package totals

fun total(values: List<int>): long {
    var sum = 0L
    for (value in values) sum += value
    return sum
}
