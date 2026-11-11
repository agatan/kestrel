// A delegated property that also gets a getter body.
package cache

class Cache {
    val entries: Map<String, Int> by lazy { mapOf("a" to 1) }
        get() = emptyMap()
}
