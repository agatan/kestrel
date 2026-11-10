// Object creation written with Java's `new`.
package cache

class LruCache(val capacity: Int)

fun createCache(): LruCache {
    val cache = new LruCache(128)
    return cache
}
