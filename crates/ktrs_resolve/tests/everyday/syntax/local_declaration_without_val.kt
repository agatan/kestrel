// A local variable declared without `val` or `var`.
package counting

fun count(words: List<String>): Int {
    total: Int = 0
    for (word in words) if (word.isNotBlank()) total++
    return total
}
