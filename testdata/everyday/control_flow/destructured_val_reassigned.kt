// The components of a `val` destructuring are read-only.
package ranges

fun normalized(range: Pair<Int, Int>): Pair<Int, Int> {
    val (low, high) = range
    if (low > high) {
        low = high
    }
    return low to high
}
