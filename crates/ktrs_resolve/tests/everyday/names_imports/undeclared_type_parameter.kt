// The function uses `T` without declaring it.
package collections

fun firstOrDefault(items: List<T>, default: T): T = items.firstOrNull() ?: default
