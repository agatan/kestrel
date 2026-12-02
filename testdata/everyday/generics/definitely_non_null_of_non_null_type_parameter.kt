// `T & Any` needs a type parameter that can be null; this `T` is already bounded by `Any`.
package lookup

class Cache<T : Any> {
    private val values = HashMap<String, T>()

    fun require(key: String): T & Any = values[key] ?: error("missing $key")

    fun put(key: String, value: T) {
        values[key] = value
    }
}
