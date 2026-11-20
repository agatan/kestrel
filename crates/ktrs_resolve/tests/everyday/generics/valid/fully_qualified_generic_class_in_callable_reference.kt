// Valid: a callable reference whose left-hand side is a fully qualified generic class with type arguments.
package shop.pricing

import kotlin.reflect.KFunction3

class PriceTable<K, V> {
    private val entries = mutableMapOf<K, V>()

    fun put(key: K, value: V): PriceTable<K, V> {
        entries[key] = value
        return this
    }
}

fun register(action: KFunction3<PriceTable<String, Int>, String, Int, PriceTable<String, Int>>, table: PriceTable<String, Int>) {
    action(table, "apple", 120)
}

fun main() {
    val put = shop.pricing.PriceTable<String, Int>::put
    register(put, PriceTable())
}
