// Strings are immutable.
package capitalizing

fun capitalize(word: String): String {
    word[0] = word[0].uppercaseChar()
    return word
}
