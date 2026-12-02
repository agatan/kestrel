// An explicit backing field keeps the mutable list private while the property exposes a read-only List.
package shop

class Cart {
    val items: List<String>
        field = mutableListOf<String>()

    fun add(item: String) {
        items.add(item)
    }

    fun total(prices: Map<String, Long>): Long = items.sumOf { prices[it] ?: 0L }
}
