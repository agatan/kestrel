// `_` asks for an inferred type argument in a call; in a declared type it is an unknown name.
class Cache<K, V> {
    private val entries = mutableMapOf<K, V>()

    fun put(key: K, value: V) {
        entries[key] = value
    }

    fun size(): Int = entries.size
}

fun describe(cache: Cache<String, _>): String = "cache of ${cache.size()} entries"

fun main() {
    val cache = Cache<String, Int>()
    cache.put("a", 1)
    println(describe(cache))
}
