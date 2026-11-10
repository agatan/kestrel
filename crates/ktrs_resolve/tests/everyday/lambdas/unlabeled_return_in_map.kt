// A bare `return` inside `map` returns from the enclosing function.
package doubling

fun doubled(values: List<Int>): List<Int> {
    return values.map { return it * 2 }
}
