// Only inline functions can have reified type parameters.
package registry

class Services {
    private val instances = HashMap<Class<*>, Any>()

    fun <reified T : Any> get(): T = instances.getValue(T::class.java) as T
}
