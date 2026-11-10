// Valid: destructuring of pairs, triples, data classes, map entries, indexed values and lists.
package parsing

data class Size(val width: Int, val height: Int, val depth: Int = 1)

fun demo(entries: Map<String, Int>, sizes: List<Size>, parts: List<String>): Int {
    val (key, value) = "a" to 1
    val (first, second, third) = Triple(1, 2, 3)
    val (width, height) = sizes.first()
    val (_, _, depth) = sizes.last()
    val (head, next) = parts
    var total = value + first + second + third + width + height + depth + head.length + next.length + key.length
    for ((name, count) in entries) total += name.length + count
    for ((index, size) in sizes.withIndex()) total += index * size.width
    for ((w, h) in sizes) total += w * h
    return total
}
