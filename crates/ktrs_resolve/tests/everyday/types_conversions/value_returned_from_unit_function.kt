// The function has no return type but returns a value.
package cache

class Cache {
    private val entries = HashMap<String, String>()

    fun put(key: String, value: String) {
        return entries.put(key, value)
    }
}
