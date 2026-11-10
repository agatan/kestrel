// Valid: extension properties with getters (and setters) only.
package strings

val String.wordCount: Int
    get() = split(' ').count { it.isNotBlank() }

var StringBuilder.lastChar: Char
    get() = this[length - 1]
    set(value) {
        setCharAt(length - 1, value)
    }

val <T> List<T>.middle: T? get() = getOrNull(size / 2)

fun words(text: String): Int = text.wordCount + (listOf(1, 2, 3).middle ?: 0)
