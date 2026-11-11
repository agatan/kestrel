// The inner class takes the type argument of the outer instance: a Registry<String> has entries of String.
package registry

class Registry<K> {
    private val entries = mutableListOf<Entry>()

    inner class Entry(val key: K, val weight: Int)

    fun add(key: K) {
        entries += Entry(key, entries.size)
    }
}

fun register(names: Registry<String>) {
    names.add("first")
    val manual = names.Entry(42, 1)
    println(manual.key)
}
