// `Int += Double` would need an Int result.
package averages

fun weighted(values: List<Double>): Int {
    var total = 0
    for (value in values) {
        total += value * 0.5
    }
    return total
}
