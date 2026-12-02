// The bound `Any` excludes nullable type arguments.
package caches

class Cache<K : Any, V : Any> {
    private val entries = HashMap<K, V>()
    fun get(key: K): V? = entries[key]
}

val cache = Cache<String, Int?>()
