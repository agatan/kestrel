// Valid: the type argument of a delegate written as `call()!!` is inferred from the property type, as without `!!`.
import kotlin.reflect.KProperty

class Slot<V>(val value: V)

operator fun <V> Slot<V>.getValue(thisRef: Any?, property: KProperty<*>): V = value

class Registry(private val slots: Map<String, Slot<*>>) {
    @Suppress("UNCHECKED_CAST")
    fun <E> find(name: String): Slot<E>? = slots[name] as Slot<E>?

    val title: String by find("title")!!
}

fun port(registry: Registry): Int {
    val port: Int by registry.find("port")!!
    return port
}
