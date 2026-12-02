// Indexed `+=` on collections whose element types are known: a list of strings (inside a
// builder with an explicit type argument too), a counter array and a map of lists.
fun greeting(): List<String> = buildList<String> {
    add("Hello")
    this[0] += ", world"
}

fun tally(words: List<String>): IntArray {
    val counts = IntArray(26)
    for (word in words) {
        counts[word.first() - 'a'] += 1
    }
    return counts
}

fun group(words: List<String>): Map<Char, List<String>> {
    val groups = mutableMapOf<Char, MutableList<String>>()
    for (word in words) {
        groups.getOrPut(word.first()) { mutableListOf() } += word
    }
    val names = mutableListOf("a", "b")
    names[1] += "c"
    return groups
}

fun expected(): List<String> = buildList {
    add("Hello")
    this[0] += ", world"
}
