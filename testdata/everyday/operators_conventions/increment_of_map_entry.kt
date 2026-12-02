// `counts[word]` is nullable, so `+=` does not work on it.
package wordcount

fun count(words: List<String>): Map<String, Int> {
    val counts = HashMap<String, Int>()
    for (word in words) {
        counts[word] += 1
    }
    return counts
}
