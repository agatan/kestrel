// A default value uses a parameter declared after it.
package ranges

fun window(start: Int = end - 10, end: Int = 100): IntRange = start..end
