// A `where` clause names a type parameter the function does not declare (typo: `E` for `T`).
fun <T> largest(items: List<T>): T where E : Comparable<T> {
    var best = items.first()
    for (item in items) {
        if (item.hashCode() > best.hashCode()) best = item
    }
    return best
}

fun main() {
    println(largest(listOf(3, 1, 2)))
}
