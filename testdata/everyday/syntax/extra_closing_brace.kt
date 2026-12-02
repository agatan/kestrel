// A block was removed but its closing brace stayed.
package inventory

class Stock(private val counts: MutableMap<String, Int>) {
    fun remove(sku: String, amount: Int) {
        val current = counts[sku] ?: 0
        counts[sku] = current - amount
        }
    }

    fun available(sku: String): Int = counts[sku] ?: 0
}
