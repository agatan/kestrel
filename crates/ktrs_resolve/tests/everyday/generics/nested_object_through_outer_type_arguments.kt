// A nested object is reached through its generic outer class written with type arguments.
class Registry<T> {
    object Defaults {
        val capacity = 16
    }
}

fun defaultCapacity(): Int = Registry<String>.Defaults.capacity

val defaults = Registry<String>.Defaults
