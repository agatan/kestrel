// A local declared with neither a type nor a value.
package collect

fun longest(words: List<String>): String {
    var best
    best = ""
    for (word in words) if (word.length > best.length) best = word
    return best
}
