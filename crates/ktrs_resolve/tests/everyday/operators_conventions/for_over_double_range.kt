// A range of Doubles cannot be iterated.
package sampling

fun samples(): List<Double> {
    val result = mutableListOf<Double>()
    for (x in 0.0..1.0) {
        result.add(x)
    }
    return result
}
