// A property with a custom getter may return another value each time.
package caches

class Cache(private val entries: Map<String, String>) {
    val latest: String?
        get() = entries.values.lastOrNull()

    fun latestLength(): Int = if (latest != null) latest.length else 0
}
