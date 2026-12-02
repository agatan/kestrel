// `normalize()` is called without argument instead of passing `::normalize`.
package text

fun normalize(word: String): String = word.trim().lowercase()

fun normalizeAll(words: List<String>): List<String> = words.map(normalize())
