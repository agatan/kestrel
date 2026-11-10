// A private nested class is used outside its outer class.
package caches

class Cache {
    private class Entry(val value: String, val expiresAt: Long)

    private val entries = HashMap<String, Entry>()

    fun put(key: String, value: String) {
        entries[key] = Entry(value, 0)
    }
}

fun entry(value: String): Any = Cache.Entry(value, 100)
