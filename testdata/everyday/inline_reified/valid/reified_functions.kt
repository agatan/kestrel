// Valid: reified type parameters for class literals, `is` checks, casts and arrays.
package registry

class Services {
    val instances = HashMap<Class<*>, Any>()

    inline fun <reified T : Any> get(): T = instances.getValue(T::class.java) as T

    inline fun <reified T : Any> register(instance: T) {
        instances[T::class.java] = instance
    }

    inline fun <reified T> all(): List<T> = instances.values.filterIsInstance<T>()
}

inline fun <reified T> isA(value: Any?): Boolean = value is T

inline fun <reified T> arrayOfSize(size: Int, fill: T): Array<T> = Array(size) { fill }

inline fun <reified T> typeName(): String = T::class.java.simpleName

inline fun <reified T> describe(value: T): String = typeName<T>() + ": " + value

val port: Int = Services().also { it.register(8080) }.get()
val name = describe("x") + isA<String>(1) + arrayOfSize(2, 0L).size + Services().all<String>().size
