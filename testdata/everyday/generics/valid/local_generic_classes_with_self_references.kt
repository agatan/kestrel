// Valid: local generic classes whose bounds and supertypes refer to their own type parameters.
package app

fun <E : Comparable<E>> sortedPairs(items: List<E>): List<Pair<E, E>> {
    class Ranked<T : Comparable<T>>(val value: T) : Comparable<Ranked<T>> {
        override fun compareTo(other: Ranked<T>): Int = value.compareTo(other.value)
    }

    class Holder<T>(val items: List<T>) where T : Comparable<T>

    class Slot<K, V : K>(val key: K, val value: V)

    val ranked = items.map { Ranked(it) }.sorted()
    val holder = Holder(ranked.map { it.value })
    val slot = Slot<Any, E>(holder, holder.items.first())
    println(slot.key)
    return ranked.zipWithNext { a, b -> a.value to b.value }
}
