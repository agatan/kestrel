// Variance on a function's type parameter, a property type parameter not used by the receiver, a defaulted lambda parameter.
package everyday.generics

fun <out T> firstOf(items: List<T>): T = items.first()

val <T> defaultValue: T? get() = null

val <K, V> Map<K, V>.firstKey: K get() = keys.first()

val pad = fun(text: String, width: Int = 10): String = text.padEnd(width)
