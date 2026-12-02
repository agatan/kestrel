// `registry[key] += x` where `set` does not accept the key's value type: kotlinc resolves it as
// `registry.get(key).plusAssign(x)` (the list is mutable) and reports nothing about `set`.
class Key<T>(val name: String)

class Registry {
    private val values = mutableMapOf<String, Any?>()

    @Suppress("UNCHECKED_CAST")
    operator fun <T> get(key: Key<T>): T = values[key.name] as T

    operator fun <T : Comparable<T>> set(key: Key<T>, value: T) {
        values[key.name] = value
    }

    operator fun set(key: Key<Int>, value: Int) {
        values[key.name] = value
    }
}

val tags = Key<MutableList<String>>("tags")

fun tag(registry: Registry, label: String) {
    registry[tags] += label
}

fun main() {
    val registry = Registry()
    registry[Key<String>("first")] = "a"
    println(registry[Key<String>("first")])
}
