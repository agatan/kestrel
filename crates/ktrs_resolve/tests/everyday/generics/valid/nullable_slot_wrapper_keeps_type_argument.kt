// A generic wrapper whose constructor takes `T?`, built from a plain `T`: the result is `Slot<T>`
// (not `Slot<T & Any>`), so it fits a `Slot<String?>` parameter.
class Slot<T>(initial: T?) {
    var value: T? = initial
}

fun <T> slotOf(value: T) = Slot(value)

class Registry<K, V>(private val values: MutableMap<K, V>) {
    fun slotFor(key: K): Slot<V> = Slot(values[key])
}

fun describe(slot: Slot<String?>): String = slot.value ?: "<empty>"

fun main() {
    val empty = slotOf<String?>(null)
    println(describe(empty))
    val registry = Registry(mutableMapOf("a" to 1))
    println(registry.slotFor("a").value)
}
