// `T` may be a non-null type; `null` is not a value of it.
package lookup

class Registry<T> {
    private val entries = HashMap<String, T>()

    fun find(name: String): T {
        if (name !in entries) return null
        return entries.getValue(name)
    }
}
