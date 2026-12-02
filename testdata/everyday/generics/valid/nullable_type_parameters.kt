// Valid: `T?` for absent values, `T & Any` for definitely non-null ones, bounds of `Any`.
package lookup

class Registry<T> {
    private val entries = HashMap<String, T>()

    fun find(name: String): T? = entries[name]

    fun require(name: String): T & Any = entries[name] ?: error("missing $name")

    fun put(name: String, value: T) {
        entries[name] = value
    }
}

fun <T : Any> firstNonNull(vararg values: T?): T = values.firstNotNullOf { it }

val registry = Registry<String?>().also { it.put("a", null) }
val first: Int = firstNonNull(null, 2)
