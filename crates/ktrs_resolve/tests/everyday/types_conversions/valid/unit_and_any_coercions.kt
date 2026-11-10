// Valid: a lambda whose last expression is not Unit where Unit is expected; `return` of Unit.
package cache

class Cache {
    private val entries = HashMap<String, String>()

    fun put(key: String, value: String) {
        entries.put(key, value)
    }

    fun putAll(values: Map<String, String>) = values.forEach { (k, v) -> entries.put(k, v) }

    fun clear(): Unit = entries.clear()

    fun touch(key: String) {
        if (key.isEmpty()) return
        return Unit
    }

    fun onEach(action: (String) -> Unit) = entries.keys.forEach(action)

    fun sizes(): Unit = onEach { it.length }
}
