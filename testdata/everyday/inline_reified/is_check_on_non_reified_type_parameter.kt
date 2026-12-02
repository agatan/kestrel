// An `is` check against a type parameter needs it to be reified.
package filtering

fun <T> onlyOfType(values: List<Any>): List<T> {
    val result = mutableListOf<T>()
    for (value in values) {
        if (value is T) result.add(value)
    }
    return result
}
